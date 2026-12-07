#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod assets;
mod audio;
mod backup;
mod file_change;
mod game_settings;
mod language;
mod lcu;
mod preferences;
mod presence;
mod session;
mod storage;
#[cfg(test)]
mod storage_tests;
mod store;
mod ui;

use assets::Assets;
use audio::{Audio, Cue};
use rune::{
    App, AppSpec, CloseResponse, Image, ImageCache, Key, KeyEvent, TextEdit, Tray, TrayEvent,
    TrayIcon, TrayItem, TraySpec, Tx, Waker,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env, fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use store::{Profile, Store};
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Accounts,
    Editor,
    Settings,
}

struct Editor {
    existing: Option<usize>,
    profile: Profile,
    name: TextEdit,
    description: TextEdit,
    gallery: assets::Gallery,
    preset_preview: Option<TrackedArtwork>,
    artwork_audition: Option<&'static str>,
    upload: Option<Upload>,
}

struct Upload {
    bytes: Vec<u8>,
    extension: String,
    preview: Image,
}

struct TrackedArtwork {
    image: Image,
    completion_seen: bool,
}

impl TrackedArtwork {
    fn new(image: Image) -> Self {
        let completion_seen = image.is_ready();
        Self {
            image,
            completion_seen,
        }
    }

    fn drawable(&self) -> Option<&Image> {
        (self.completion_seen && self.image.error().is_none()).then_some(&self.image)
    }

    fn publish_completion(&mut self) -> bool {
        if self.completion_seen || !self.image.is_ready() {
            return false;
        }
        self.completion_seen = true;
        self.drawable().is_some()
    }
}

enum Status {
    Raw(String),
    Localized(&'static str, fluent_bundle::FluentArgs<'static>),
}

impl Default for Status {
    fn default() -> Self {
        Self::Raw(String::new())
    }
}

impl Status {
    fn text(&self, locale: language::Localizer) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Raw(text) => text.as_str().into(),
            Self::Localized(id, args) => locale.format(id, Some(args)),
        }
    }
}

enum OperationEvent {
    Progress(&'static str),
    Finished(Box<Store>, io::Result<Outcome>),
}

enum Outcome {
    Session(Option<String>, Vec<String>),
    Message(String),
    BackupCompleted(BackupAction, usize),
}

#[derive(Clone, Copy)]
enum Deletion {
    One(usize),
    All,
}

#[derive(Clone, Copy)]
enum BackupAction {
    Export,
    Restore,
}

struct BackupPrompt {
    action: BackupAction,
    path: PathBuf,
    password: TextEdit,
    confirmation: TextEdit,
    validation_error: Option<&'static str>,
}

impl BackupPrompt {
    fn new(action: BackupAction, path: PathBuf) -> Self {
        Self {
            action,
            path,
            password: TextEdit::new("").secure(),
            confirmation: TextEdit::new("").secure(),
            validation_error: None,
        }
    }
}

impl Drop for BackupPrompt {
    fn drop(&mut self) {
        self.password.text.zeroize();
        self.confirmation.text.zeroize();
    }
}

struct Operation {
    events: mpsc::Receiver<OperationEvent>,
    profiles: Vec<Profile>,
    config: store::AppConfig,
}

impl Editor {
    fn new(existing: Option<usize>, profile: Profile) -> Self {
        let name = if profile
            .extra
            .get("has_custom_name")
            .and_then(Value::as_bool)
            == Some(false)
        {
            ""
        } else {
            &profile.profile_name
        };
        Self {
            existing,
            name: TextEdit::new(name),
            description: TextEdit::new(&profile.description),
            gallery: assets::Gallery::find_preset(&profile.custom_background_image)
                .map(|(gallery, _)| gallery)
                .unwrap_or_default(),
            preset_preview: None,
            artwork_audition: None,
            upload: None,
            profile,
        }
    }
}

struct Desktop {
    store: Option<Store>,
    page: Page,
    settings_tab: ui::SettingsTab,
    editor: Editor,
    selected: Option<usize>,
    card_bounds: HashMap<String, [f32; 4]>,
    drop_target: Option<usize>,
    delete_confirmation: Option<Deletion>,
    assets: Option<Assets>,
    wallpapers: HashMap<String, TrackedArtwork>,
    wallpaper_results: Option<mpsc::Receiver<(String, Image)>>,
    wallpaper_sender: Option<mpsc::Sender<(String, Image)>>,
    pending_wallpapers: Vec<String>,
    thumbnails: HashMap<&'static str, TrackedArtwork>,
    audio: Audio,
    status: Status,
    dimensions: Option<(f32, f32)>,
    save_geometry_at: Option<f64>,
    waker: Option<Waker>,
    operation: Option<Operation>,
    trusted_owner: Option<String>,
    tray_available: bool,
    backup_prompt: Option<BackupPrompt>,
    watch: Option<lcu::Watch>,
    update_check: Option<mpsc::Receiver<Option<String>>>,
    latest_version: Option<String>,
    presence: Arc<Mutex<Option<presence::Proxy>>>,
    cancel: Arc<AtomicBool>,
    preview: bool,
    _preview_data: Option<tempfile::TempDir>,
    heap_compacted: bool,
    heap_compacted_late: bool,
    update_check_started: bool,
}

impl Desktop {
    fn open() -> Self {
        // Headless Rune flags must never render the real store, in any build.
        let preview = env::var_os("RIOT_SWITCHER_PREVIEW").is_some_and(|value| value == "1")
            || assets::headless_requested();
        Self::open_mode(preview)
    }

    fn open_mode(preview: bool) -> Self {
        let mut preview_data = None;
        let result = if preview {
            Self::preview_store().map(|(data, store)| {
                preview_data = Some(data);
                store
            })
        } else {
            env::var_os("RIOT_SWITCHER_DATA_DIR")
                .map(PathBuf::from)
                .map(Ok)
                .unwrap_or_else(Store::default_root)
                .and_then(Store::open)
        };
        let (store, status) = match result {
            Ok(store) => {
                let status = if preview {
                    Status::Raw("Preview mode · sample accounts".into())
                } else if store.load_warnings().is_empty() {
                    Status::default()
                } else {
                    Status::Raw(store.load_warnings().join(" "))
                };
                (Some(store), status)
            }
            Err(error) => {
                diagnostic("open data", Some(error.kind()));
                (
                    None,
                    Status::Raw(sanitize_for_display(&format!(
                        "Could not open Riot Switcher data. {error}"
                    ))),
                )
            }
        };
        Self {
            store,
            page: Page::Accounts,
            settings_tab: ui::SettingsTab::default(),
            editor: Editor::new(None, Profile::empty()),
            selected: None,
            card_bounds: HashMap::new(),
            drop_target: None,
            delete_confirmation: None,
            assets: None,
            wallpapers: HashMap::new(),
            wallpaper_results: None,
            wallpaper_sender: None,
            pending_wallpapers: Vec::new(),
            thumbnails: HashMap::new(),
            audio: Audio::default(),
            status,
            dimensions: None,
            save_geometry_at: None,
            waker: None,
            operation: None,
            trusted_owner: None,
            tray_available: false,
            backup_prompt: None,
            watch: None,
            update_check: None,
            latest_version: None,
            presence: Arc::new(Mutex::new(None)),
            cancel: Arc::new(AtomicBool::new(false)),
            preview,
            _preview_data: preview_data,
            heap_compacted: false,
            heap_compacted_late: false,
            update_check_started: false,
        }
    }

    fn preview_store() -> io::Result<(tempfile::TempDir, Store)> {
        let data = tempfile::Builder::new()
            .prefix("riot-switcher-preview-")
            .tempdir()?;
        let mut store = Store::open(data.path().to_owned())?;
        for (name, pbe, background) in [
            ("Example Live", false, "preset/13.webp"),
            ("Example PBE", true, "preset/18.webp"),
            ("Sample 03", false, "preset/9.webp"),
            ("Sample 04", true, "preset/11.webp"),
            ("Sample 05", false, "preset/12.webp"),
            ("Sample 06", true, "preset/14.webp"),
            ("Sample 07", false, "preset/15.webp"),
            ("Sample 08", true, "preset/16.webp"),
            ("Sample 09", false, "preset/17.webp"),
            ("Sample 10", true, "preset/19.webp"),
            ("Sample 11", false, "preset/20.webp"),
            ("Sample 12", true, "preset/league-ahri.webp"),
        ] {
            let mut profile = Profile::empty();
            profile.profile_name = name.into();
            profile.use_pbe = Some(pbe);
            profile.custom_background_image = background.into();
            store.save_profile(None, profile)?;
        }
        Ok((data, store))
    }

    fn preview_blocks(&mut self) -> bool {
        if self.preview {
            self.status = Status::Raw("This action is disabled in preview mode.".into());
        }
        self.preview
    }

    fn setup(&mut self, waker: Waker) {
        self.waker = Some(waker);
        self.restore_view_assets();
    }

    fn restore_view_assets(&mut self) {
        if self.assets.is_some() {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        self.assets = Some(Assets::new(waker));
        self.load_wallpapers(true);
        if self.page == Page::Editor && self.editor.upload.is_none() {
            self.editor.preset_preview =
                self.load_preset_preview(&self.editor.profile.custom_background_image);
        }
    }

    fn request_thumbnail(&mut self, path: &'static str) -> Option<&TrackedArtwork> {
        if self.page != Page::Editor {
            return None;
        }
        if let std::collections::hash_map::Entry::Vacant(entry) = self.thumbnails.entry(path)
            && let Some(image) = self
                .assets
                .as_ref()
                .and_then(|assets| assets.thumbnail(self.editor.gallery, path))
        {
            return Some(entry.insert(TrackedArtwork::new(image)));
        }
        None
    }

    fn ready_thumbnail(&self, path: &str) -> Option<&Image> {
        self.thumbnails.get(path)?.drawable()
    }

    fn show_gallery(&mut self, gallery: assets::Gallery) -> bool {
        if self.editor.gallery == gallery {
            return false;
        }
        self.editor.gallery = gallery;
        self.editor.artwork_audition = None;
        self.thumbnails.clear();
        self.play(Cue::Navigation);
        true
    }

    fn refresh_wallpapers(&mut self) {
        self.load_wallpapers(false);
    }

    fn load_wallpapers(&mut self, startup: bool) {
        let Some(store) = &self.store else { return };
        // Drop queued startup results before an edit can replace the same files.
        self.wallpaper_results = None;
        self.wallpaper_sender = None;
        let mut old = std::mem::take(&mut self.wallpapers);
        let mut wanted: Vec<String> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for profile in store.profiles() {
            let path = &profile.custom_background_image;
            if !path.is_empty() && seen.insert(path.clone()) {
                wanted.push(path.clone());
            }
        }
        self.wallpapers = wanted
            .iter()
            .filter_map(|path| old.remove(path).map(|image| (path.clone(), image)))
            .collect();
        if startup {
            // Decoding every profile's artwork up front costs ~0.7MB and a
            // decode per profile even for cards far below the fold. Defer:
            // poll requests paths as their cards scroll into view (cards
            // show the default art meanwhile, as they already do while a
            // decode is in flight).
            self.pending_wallpapers = wanted
                .into_iter()
                .filter(|path| !self.wallpapers.contains_key(path))
                .collect();
            self.request_visible_wallpapers();
            return;
        }
        self.pending_wallpapers.clear();
        let Some(assets) = &self.assets else { return };
        for path in &wanted {
            if self.wallpapers.contains_key(path) {
                continue;
            }
            if let Some(image) = assets.preset_background(path).map(TrackedArtwork::new) {
                self.wallpapers.insert(path.clone(), image);
            } else if let Some(image) = Assets::local_background(&assets.cache, store.root(), path)
                && (!assets.headless || image.wait().is_ok())
            {
                self.wallpapers
                    .insert(path.clone(), TrackedArtwork::new(image));
            }
        }
    }

    /// Loads one profile's wallpaper now (preset through the cache, local
    /// file on a feeder thread), removing it from the deferred set.
    fn load_wallpaper_path(&mut self, path: &str) {
        self.pending_wallpapers.retain(|pending| pending != path);
        if self.wallpapers.contains_key(path) {
            return;
        }
        let Some(assets) = &self.assets else { return };
        let Some(store) = &self.store else { return };
        if let Some(image) = assets.preset_background(path).map(TrackedArtwork::new) {
            self.wallpapers.insert(path.to_owned(), image);
            return;
        }
        if assets.headless {
            if let Some(image) = Assets::local_background(&assets.cache, store.root(), path)
                && image.wait().is_ok()
            {
                self.wallpapers
                    .insert(path.to_owned(), TrackedArtwork::new(image));
            }
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        if self.wallpaper_sender.is_none() {
            let (send, receive) = mpsc::channel();
            self.wallpaper_sender = Some(send);
            self.wallpaper_results = Some(receive);
        }
        let Some(send) = self.wallpaper_sender.clone() else {
            return;
        };
        let root = store.root().to_owned();
        let cache = assets.cache.clone();
        let path = path.to_owned();
        thread::spawn(move || {
            if let Some(image) = Assets::local_background(&cache, &root, &path) {
                let _ = send.send((path, image));
                waker();
            }
        });
    }

    fn wallpaper_visible(&self, path: &str, window: (f32, f32)) -> bool {
        // Viewport only: a generous margin would keep every row's decode in
        // the startup batch on small windows.
        const MARGIN: f32 = 0.0;
        self.profiles()
            .iter()
            .filter(|profile| profile.custom_background_image == path)
            .any(|profile| {
                self.card_bounds.get(&profile.directory_name).is_some_and(
                    |&[left, top, width, height]| {
                        left < window.0 + MARGIN
                            && top < window.1 + MARGIN
                            && left + width > -MARGIN
                            && top + height > -MARGIN
                    },
                )
            })
    }

    fn request_visible_wallpapers(&mut self) -> bool {
        if self.pending_wallpapers.is_empty() {
            return false;
        }
        let Some(window) = self.dimensions else {
            return false;
        };
        let ready: Vec<String> = self
            .pending_wallpapers
            .iter()
            .filter(|path| self.wallpaper_visible(path, window))
            .cloned()
            .collect();
        for path in &ready {
            self.load_wallpaper_path(path);
        }
        !ready.is_empty()
    }

    fn profiles(&self) -> &[Profile] {
        match &self.operation {
            Some(operation) => &operation.profiles,
            None => self.store.as_ref().map_or(&[], Store::profiles),
        }
    }

    fn app_config(&self) -> Option<&store::AppConfig> {
        match &self.operation {
            Some(operation) => Some(&operation.config),
            None => self.store.as_ref().map(Store::app),
        }
    }

    fn config(&self, key: &str) -> Value {
        if let Some(operation) = &self.operation {
            return operation.config.value(key);
        }
        self.store
            .as_ref()
            .map_or(Value::Null, |store| store.config(key))
    }

    fn localizer(&self) -> language::Localizer {
        language::Localizer::new(self.config("SelectedLanguage").as_str().unwrap_or("en_US"))
    }

    fn set_config(&mut self, key: &str, value: Value) {
        if self.operation.is_some() {
            return;
        }
        if let Some(store) = &mut self.store
            && let Err(error) = store.set_config(key, value)
        {
            self.error(error);
        }
    }

    fn play(&mut self, cue: Cue) {
        if self.config("AppAudioEnabled").as_bool().unwrap_or(true) {
            // Borrow the style ID independently of the mixer so hover stays allocation-free.
            let style = if let Some(operation) = &self.operation {
                operation.config.ui_style.as_deref()
            } else {
                self.store
                    .as_ref()
                    .and_then(|store| store.app().ui_style.as_deref())
            };
            self.audio.play(cue, style.unwrap_or("league_client"));
        }
    }

    fn error(&mut self, error: impl std::fmt::Display) {
        self.status = Status::Raw(sanitize_for_display(&error.to_string()));
        self.play(Cue::Error);
    }

    fn show(&mut self, page: Page) {
        if self.operation.is_some() {
            return;
        }
        if page == Page::Editor {
            self.edit(None);
        } else {
            self.leave_editor(page);
        }
        self.play(Cue::Navigation);
    }

    fn leave_editor(&mut self, page: Page) {
        if self.page == Page::Editor {
            self.editor.upload = None;
            self.editor.preset_preview = None;
            self.editor.artwork_audition = None;
            self.thumbnails.clear();
            // Editor visits decode gallery thumbnails; hand the scratch back.
            riot_processes::compact_process_heap();
        }
        self.page = page;
    }

    fn restore_focus_after_edit(&self, tx: &mut Tx) {
        let ring = tx.focus_visible();
        if let Some(profile) = self
            .editor
            .existing
            .and_then(|index| self.profiles().get(index))
        {
            tx.focus(format!("manage-{}", profile.directory_name), ring);
        } else {
            tx.focus("add-account", ring);
        }
        tx.instant();
    }

    fn edit(&mut self, existing: Option<usize>) {
        if self.store.is_none() || self.operation.is_some() {
            return;
        }
        let mut profile = existing
            .and_then(|index| self.profiles().get(index).cloned())
            .unwrap_or_else(Profile::empty);
        // Resolve legacy inheritance when editing. New accounts always start on LIVE.
        profile.use_pbe = Some(
            store::Patchline::resolve(
                &profile,
                existing.is_some() && self.config("UsePbe").as_bool().unwrap_or(false),
            )
            .is_pbe(),
        );
        let preview = self.load_preset_preview(&profile.custom_background_image);
        self.editor = Editor::new(existing, profile);
        self.editor.preset_preview = preview;
        // The editor preview needs this profile's art now, visible or not.
        let background = self.editor.profile.custom_background_image.clone();
        if !background.is_empty() {
            self.load_wallpaper_path(&background);
        }
        self.thumbnails.clear();
        self.page = Page::Editor;
    }

    fn ready_wallpaper(&self, path: &str) -> Option<&Image> {
        self.wallpapers.get(path)?.drawable()
    }

    fn load_preset_preview(&self, path: &str) -> Option<TrackedArtwork> {
        // The preview already falls back to the full-size wallpaper, whose completion is polled.
        if self.wallpapers.contains_key(path) {
            return None;
        }
        self.assets
            .as_ref()?
            .preset_background(path)
            .map(TrackedArtwork::new)
    }

    fn select_background(&mut self, path: &str) -> bool {
        let audition_cleared = self.editor.artwork_audition.take().is_some();
        if self.editor.profile.custom_background_image != path || self.editor.upload.is_some() {
            self.editor.profile.custom_background_image = path.into();
            self.editor.preset_preview = self.load_preset_preview(path);
            self.editor.upload = None;
        } else if !audition_cleared {
            return false;
        }
        self.play(Cue::Click);
        true
    }

    fn save_editor(&mut self) {
        let Some(store) = &mut self.store else { return };
        let mut profile = self.editor.profile.clone();
        profile.profile_name.clone_from(&self.editor.name.text);
        profile
            .description
            .clone_from(&self.editor.description.text);
        let imported = if let Some(upload) = &self.editor.upload {
            match store.import_background(&upload.bytes, &upload.extension) {
                Ok(location) => {
                    profile.custom_background_image.clone_from(&location);
                    Some(location)
                }
                Err(error) => {
                    self.error(error);
                    return;
                }
            }
        } else {
            None
        };
        match store.save_profile(self.editor.existing, profile) {
            Ok(()) => {
                if imported.is_none()
                    && let Some(mut preview) = self.editor.preset_preview.take()
                {
                    preview.publish_completion();
                    self.wallpapers
                        .insert(self.editor.profile.custom_background_image.clone(), preview);
                }
                self.refresh_wallpapers();
                self.leave_editor(Page::Accounts);
                self.status = Status::default();
                self.play(Cue::Confirm);
            }
            Err(error) => {
                if let Some(location) = imported
                    && let Ok(Some(path)) = store.local_background(&location)
                {
                    let _ = fs::remove_file(path);
                }
                self.error(error);
            }
        }
    }

    fn upload_background(&mut self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let Some(assets) = &self.assets else {
            return Ok(());
        };
        let (bytes, extension) = assets::read_artwork(path)?;
        let preview = assets.decode_upload(&bytes)?;
        self.editor.preset_preview = None;
        self.editor.artwork_audition = None;
        self.editor.upload = Some(Upload {
            bytes,
            extension,
            preview,
        });
        self.status = Status::default();
        Ok(())
    }

    fn delete_selected(&mut self) {
        // Peek first: consuming the confirmation before discovering the store
        // is unavailable made the dialog vanish with no effect and no message.
        if self.operation.is_some() || self.store.is_none() {
            return;
        }
        let (Some(action), Some(store)) = (self.delete_confirmation.take(), &mut self.store) else {
            return;
        };
        let result = match action {
            Deletion::One(index) => store.delete_profile(index),
            Deletion::All => store.delete_all_profiles(),
        };
        self.selected = None;
        self.refresh_wallpapers();
        match result {
            Ok(()) => {
                self.status = Status::default();
                self.play(Cue::Confirm);
            }
            Err(error) => self.error(error),
        }
    }

    fn clean_logs(&mut self) {
        if self.preview_blocks() {
            return;
        }
        self.run_operation("Cleaning Riot log files…", |store, _| {
            session::clean_logs(store).map(Outcome::Message)
        });
    }

    fn change_vanguard(&mut self, start: bool) {
        if self.preview_blocks() {
            return;
        }
        self.run_operation("Updating the Vanguard service…", move |_, _| {
            session::vanguard(start).map(Outcome::Message)
        });
    }

    fn move_selected(&mut self, index: usize, direction: isize) {
        let Some(target) = index.checked_add_signed(direction) else {
            return;
        };
        self.reorder(index, target);
    }

    fn reorder(&mut self, index: usize, target: usize) {
        if self.operation.is_some() {
            return;
        }
        let Some(store) = &mut self.store else { return };
        match store.move_profile(index, target) {
            Ok(()) => {
                self.selected = Some(target);
                self.play(Cue::Click);
            }
            Err(error) => self.error(error),
        }
    }

    fn card_at(&self, [x, y]: [f32; 2]) -> Option<usize> {
        self.profiles().iter().position(|profile| {
            self.card_bounds
                .get(&profile.directory_name)
                .is_some_and(|&[left, top, w, h]| {
                    (left..left + w).contains(&x) && (top..top + h).contains(&y)
                })
        })
    }

    fn initial_size(&self) -> (f32, f32) {
        let size = self.config("WindowSize");
        match (size[0].as_f64(), size[1].as_f64()) {
            (Some(width), Some(height)) => (
                width.clamp(960.0, 7680.0) as f32,
                height.clamp(540.0, 4320.0) as f32,
            ),
            _ => (960.0, 540.0),
        }
    }

    fn save_geometry(&mut self) {
        if let Some((width, height)) = self.dimensions
            && (width, height) != self.initial_size()
        {
            self.set_config("WindowSize", json!([width.round(), height.round()]));
        }
    }

    fn poll(&mut self, seconds: f64, tx: &mut Tx) -> bool {
        let mut changed = self.poll_operation();
        while let Some(results) = &self.wallpaper_results {
            match results.try_recv() {
                Ok((path, image)) => {
                    let artwork = TrackedArtwork::new(image);
                    changed |= artwork.drawable().is_some();
                    self.wallpapers.insert(path, artwork);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => self.wallpaper_results = None,
            }
        }
        changed |= self.request_visible_wallpapers();
        for artwork in self
            .thumbnails
            .values_mut()
            .chain(self.editor.preset_preview.iter_mut())
            .chain(self.wallpapers.values_mut())
        {
            changed |= artwork.publish_completion();
        }
        if let (Some(watch), Some(store)) = (&self.watch, &mut self.store)
            && let Some(stats) = watch.latest()
            // Stats describe whoever is signed in; never stamp them onto the
            // watch-start profile when the account clearly changed underneath.
            && !stats
                .get("summoner_name")
                .and_then(Value::as_str)
                .is_some_and(|live| {
                    store
                        .profiles()
                        .iter()
                        .find(|profile| profile.directory_name == watch.directory_name)
                        .and_then(|profile| profile.extra.get("summoner_name"))
                        .and_then(Value::as_str)
                        .is_some_and(|known| !known.is_empty() && known != live)
                })
        {
            match store.update_stats(&watch.directory_name, stats) {
                Ok(update) => changed |= update,
                Err(error) => {
                    self.error(error);
                    changed = true;
                }
            }
        }
        if let Some(result) = self
            .update_check
            .as_ref()
            .and_then(|check| check.try_recv().ok())
        {
            self.update_check = None;
            self.latest_version = result;
            changed = true;
        }
        if !self.heap_compacted {
            tx.wake_at(3.0);
        }
        if !self.heap_compacted && seconds >= 3.0 {
            // One compaction after startup churn settles (first frames, image
            // decodes): returns free heap segments to the OS so idle private
            // bytes reflect live data, not launch scratch. The update check
            // also starts here instead of on_ready, keeping its thread and
            // TLS client build out of the first-frame window.
            self.heap_compacted = true;
            riot_processes::compact_process_heap();
            if !self.update_check_started {
                self.update_check_started = true;
                self.check_updates();
            }
        }
        if !self.heap_compacted_late {
            tx.wake_at(10.0);
            if seconds >= 10.0 {
                // Second compaction once lazy loads and first interactions
                // have churned through the heap.
                self.heap_compacted_late = true;
                riot_processes::compact_process_heap();
            }
        }
        if let Some(deadline) = self.save_geometry_at {
            if seconds >= deadline {
                if self.operation.is_some() {
                    return changed;
                }
                self.save_geometry_at = None;
                self.save_geometry();
                return true;
            }
            tx.wake_at(deadline);
        }
        changed
    }

    fn check_updates(&mut self) {
        if self.preview
            || !self.config("CheckForUpdates").as_bool().unwrap_or(true)
            || self.update_check.is_some()
        {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        self.update_check = Some(receiver);
        thread::spawn(move || {
            let _ = sender.send(lcu::update_available().ok().flatten());
            waker();
        });
    }

    fn start_watch(&mut self) {
        if !self.preview
            && let (Some(store), Some(owner), Some(waker)) =
                (&self.store, &self.trusted_owner, &self.waker)
        {
            self.watch = lcu::Watch::start(store, owner, waker.clone());
        }
    }

    fn owns_active_session(&self, profile: &Profile) -> bool {
        self.trusted_owner.as_deref() == Some(profile.profile_name.as_str())
            && self.config(session::OWNER_KEY).as_str() == self.trusted_owner.as_deref()
    }
}

impl Desktop {
    // Session switching, backups and background operations.

    fn start_or_stop(&mut self, index: usize) {
        if self.preview_blocks() || self.operation.is_some() {
            return;
        }
        let Some(target) = self.profiles().get(index).cloned() else {
            return;
        };
        let stop = self.owns_active_session(&target);
        let trusted = self.trusted_owner.clone();
        let watch = self.watch.take();
        let presence = self.presence.clone();
        let cancel = self.cancel.clone();
        cancel.store(false, Ordering::Relaxed);
        self.play(Cue::Confirm);
        self.run_operation("Preparing session…", move |store, progress| {
            drop(watch);
            session::change(
                store,
                (!stop).then_some(target),
                trusted,
                &presence,
                &cancel,
                progress,
            )
            .map(|(owner, warnings)| Outcome::Session(owner, warnings))
        });
    }

    fn prepare_backup(&mut self, path: PathBuf, action: BackupAction) {
        if self.preview_blocks() || self.operation.is_some() || self.store.is_none() {
            return;
        }
        if matches!(action, BackupAction::Restore)
            && let Err(error) = backup::check_format(&path)
        {
            self.error(error);
            return;
        }
        self.backup_prompt = Some(BackupPrompt::new(action, path));
    }

    fn confirm_backup(&mut self) {
        let Some(prompt) = &mut self.backup_prompt else {
            return;
        };
        let validation_error = match prompt.action {
            BackupAction::Export
                if prompt.password.text.chars().count() < 12
                    || prompt.password.text != prompt.confirmation.text =>
            {
                Some("backup-passwords-must-match")
            }
            BackupAction::Restore if prompt.password.text.is_empty() => {
                Some("backup-password-required")
            }
            _ => None,
        };
        if let Some(error) = validation_error {
            prompt.validation_error = Some(error);
            self.play(Cue::Error);
            return;
        }
        let Some(mut prompt) = self.backup_prompt.take() else {
            return;
        };
        let path = std::mem::take(&mut prompt.path);
        let action = prompt.action;
        let password = Zeroizing::new(std::mem::take(&mut prompt.password.text));
        self.run_operation("Preparing backup…", move |store, progress| {
            let count = match action {
                BackupAction::Export => {
                    progress("Packing and encrypting account files…");
                    backup::export(store, &path, &password)?
                }
                BackupAction::Restore => {
                    progress("Verifying and restoring account files…");
                    backup::import(store, &path, &password)?
                }
            };
            Ok(Outcome::BackupCompleted(action, count))
        });
    }

    fn run_operation(
        &mut self,
        status: &'static str,
        run: impl FnOnce(&mut Store, &dyn Fn(&'static str)) -> io::Result<Outcome> + Send + 'static,
    ) {
        if self.operation.is_some() {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let Some(mut store) = self.store.take() else {
            return;
        };
        let config = store.config_snapshot();
        let profiles = store.profiles().to_vec();
        let (sender, events) = mpsc::channel();
        thread::spawn(move || {
            let stage = std::cell::Cell::new(status);
            let result = run(&mut store, &|message| {
                stage.set(message);
                let _ = sender.send(OperationEvent::Progress(message));
                waker();
            });
            if let Err(error) = &result {
                diagnostic(stage.get(), Some(error.kind()));
            }
            let _ = sender.send(OperationEvent::Finished(Box::new(store), result));
            waker();
        });
        self.status = Status::Raw(status.into());
        self.selected = None;
        self.operation = Some(Operation {
            events,
            config,
            profiles,
        });
    }

    fn poll_operation(&mut self) -> bool {
        let mut changed = false;
        while let Some(operation) = &self.operation {
            match operation.events.try_recv() {
                Ok(OperationEvent::Progress(message)) => {
                    self.status = Status::Raw(message.into());
                    changed = true;
                }
                Ok(OperationEvent::Finished(store, result)) => {
                    self.operation = None;
                    let store = self.store.insert(*store);
                    match result {
                        Ok(Outcome::Session(owner, warnings)) => {
                            self.trusted_owner = owner;
                            self.status = if warnings.is_empty() {
                                match &self.trusted_owner {
                                    Some(owner) => Status::Localized(
                                        "session-started",
                                        fluent_bundle::FluentArgs::from_iter([(
                                            "name",
                                            owner.clone(),
                                        )]),
                                    ),
                                    None => Status::Localized(
                                        "session-stopped",
                                        fluent_bundle::FluentArgs::new(),
                                    ),
                                }
                            } else {
                                Status::Raw(sanitize_for_display(&warnings.join(" ")))
                            };
                            self.start_watch();
                        }
                        Ok(Outcome::Message(message)) => {
                            self.status = Status::Raw(message);
                            self.play(Cue::Confirm);
                        }
                        Ok(Outcome::BackupCompleted(action, count)) => {
                            let id = match action {
                                BackupAction::Restore => {
                                    self.wallpapers.clear();
                                    self.refresh_wallpapers();
                                    "backup-restored"
                                }
                                BackupAction::Export => "backup-exported",
                            };
                            self.status = Status::Localized(
                                id,
                                fluent_bundle::FluentArgs::from_iter([("count", count)]),
                            );
                            self.play(Cue::Confirm);
                        }
                        Err(error) => {
                            if store.config(session::OWNER_KEY).as_str()
                                != self.trusted_owner.as_deref()
                            {
                                self.trusted_owner = None;
                            }
                            self.error(error);
                            if self.watch.is_none() {
                                self.start_watch();
                            }
                        }
                    }
                    return true;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.operation = None;
                    self.error("The worker stopped unexpectedly. Reopen Riot Switcher to recover.");
                    return true;
                }
            }
        }
        changed
    }

    fn save_before_exit(&mut self) -> bool {
        if self.operation.is_some() {
            // Ask the worker to stop at the next stage boundary instead of
            // trapping the user into killing the process mid-publication.
            self.cancel.store(true, Ordering::Relaxed);
            self.status = Status::Raw("Cancelling the current operation…".into());
            return false;
        }
        self.save_geometry();
        true
    }
}

impl Desktop {
    // Window/tray lifecycle.

    fn close(&mut self, tx: &mut Tx) -> CloseResponse {
        if !self.save_before_exit() {
            return CloseResponse::Defer;
        }
        if self.tray_available && self.config("CloseToTray").as_bool().unwrap_or(false) {
            self.backup_prompt = None;
            self.wallpaper_results = None;
            self.wallpaper_sender = None;
            self.pending_wallpapers.clear();
            self.wallpapers.clear();
            self.thumbnails.clear();
            self.editor.preset_preview = None;
            self.editor.artwork_audition = None;
            self.assets = None;
            self.audio = Audio::default();
            riot_processes::compact_process_heap();
            CloseResponse::Close
        } else {
            tx.quit();
            CloseResponse::Defer
        }
    }

    fn dismiss_with_focus(&mut self, tx: &mut Tx) -> bool {
        let page = self.page;
        let handled = self.dismiss();
        if page == Page::Editor && self.page == Page::Accounts {
            self.restore_focus_after_edit(tx);
        }
        handled
    }

    fn dismiss(&mut self) -> bool {
        if self.backup_prompt.take().is_some() || self.delete_confirmation.take().is_some() {
            self.play(Cue::Cancel);
            true
        } else if self.page == Page::Editor {
            self.leave_editor(Page::Accounts);
            self.play(Cue::Cancel);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
/// Errors shown in the UI must never carry absolute paths: screenshots and
/// streams would leak the Windows username and folder layout. Paths collapse
/// to their final component; detail stays in the (stderr-only) diagnostics.
fn sanitize_for_display(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let is_start = |index: usize| {
        (chars[index].is_ascii_alphabetic()
            && chars.get(index + 1) == Some(&':')
            && matches!(chars.get(index + 2), Some('\\' | '/')))
            || (chars[index] == '\\' && chars.get(index + 1) == Some(&'\\'))
    };
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if is_start(index) {
            let start = index;
            loop {
                while index < chars.len()
                    && !chars[index].is_whitespace()
                    && !matches!(chars[index], '"' | '\'' | '(' | ')' | ',' | ';' | '[' | ']')
                {
                    index += 1;
                }
                // Paths routinely contain spaces ("Riot Switcher\data\..."):
                // cross a space only when the next segment continues a path.
                let mut next = index + 1;
                while next < chars.len()
                    && !chars[next].is_whitespace()
                    && !matches!(chars[next], '"' | '\'' | '(' | ')' | ',' | ';' | '[' | ']')
                {
                    next += 1;
                }
                let continues = index < chars.len()
                    && chars[index].is_whitespace()
                    && chars[index + 1..next]
                        .iter()
                        .any(|c| matches!(c, '\\' | '/'));
                if !continues {
                    break;
                }
                index += 1;
            }
            let path: String = chars[start..index].iter().collect();
            let base = path
                .rsplit(['\\', '/'])
                .find(|part| !part.is_empty())
                .unwrap_or("file");
            out.push_str(base);
        } else {
            out.push(chars[index]);
            index += 1;
        }
    }
    out
}

fn diagnostic(operation: &'static str, kind: Option<io::ErrorKind>) {
    if cfg!(debug_assertions)
        && env::var_os("RIOT_SWITCHER_DIAGNOSTICS").is_some_and(|value| value == "1")
    {
        use std::io::Write as _;
        let _ = match kind {
            Some(kind) => writeln!(io::stderr(), "Riot Switcher: {operation}: {kind:?}"),
            None => writeln!(io::stderr(), "Riot Switcher: {operation}"),
        };
    }
}

fn main() -> io::Result<()> {
    rune::set_app_icon(assets::asset!("icon.ico").to_vec()).map_err(io::Error::other)?;
    let desktop = Desktop::open();
    let preview = desktop.preview;
    let tray_ok = desktop.store.is_some();
    let color_scheme = ui::color_scheme(&desktop);
    let mut spec = AppSpec::new(
        "Riot Switcher",
        desktop.initial_size(),
        Desktop::open,
        ui::view,
    );
    spec.min_size = Some((960.0, 540.0));
    spec.fonts = assets::FONTS;
    spec.families = ("Spiegel", "ui-monospace");
    spec.setup = Some(Desktop::setup);
    spec.poll = Some(Desktop::poll);
    spec.on_key = Some(|desktop, event: &KeyEvent, tx| {
        event.key == Key::Escape && desktop.dismiss_with_focus(tx)
    });
    let app = App::new(spec)
        .color_scheme(color_scheme)
        .init(move || desktop)
        // The normal accounts view can render on the CPU. Let Rune start the GPU
        // only when a frame needs it rather than warming it in the background.
        .cpu_first(rune::CpuFirst::Only)
        .keep_running()
        .release_gpu_when_closed()
        .on_close_request(Desktop::close);
    let handle = app.handle();
    let mut tray = None;
    app.on_ready(move |_| {
        if preview || !tray_ok {
            return;
        }
        if tray.is_some() {
            // Rune runs on_ready again for the reopened native window.
            handle.update(|s, _| s.restore_view_assets());
            return;
        }
        let cache = ImageCache::new(Arc::new(|| {}));
        let icon = cache.load_scaled(&assets::asset!("icon_nobg.png")[..], 32.0, 1.0);
        if icon.wait().is_err() {
            diagnostic("decode tray icon", None);
            return;
        }
        let Some((w, h, rgba)) = icon.pixels().to_rgba() else {
            diagnostic("convert tray icon", None);
            return;
        };
        let spec = TraySpec::new("RiotSwitcher", "Riot Switcher", TrayIcon::rgba(w, h, rgba))
            .tooltip("Riot Switcher")
            .menu(vec![
                TrayItem::action("open", "Open Riot Switcher"),
                TrayItem::action("quit", "Exit"),
            ]);
        let tray_handle = handle.clone();
        tray = Tray::new(spec, move |event| match event {
            TrayEvent::Activate { .. } => tray_handle.open(),
            TrayEvent::Menu(action) if action == "open" => tray_handle.open(),
            TrayEvent::Menu(action) if action == "quit" => {
                tray_handle.open();
                tray_handle.update(|s, tx| {
                    if s.save_before_exit() {
                        tx.quit();
                    }
                });
            }
            _ => {}
        })
        .ok();
        let available = tray.is_some();
        if !available {
            diagnostic("create tray icon", None);
        }
        handle.update(move |s, _| {
            s.tray_available = available;
        });
    })
    .run();
    Ok(())
}
