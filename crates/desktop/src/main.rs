#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod assets;
mod audio;
mod backup;
mod file_change;
mod game_settings;
mod language;
mod lcu;
mod maintenance;
mod preferences;
mod presence;
mod session;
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
    sync::{Arc, Mutex, mpsc},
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

enum SessionEvent {
    Progress(&'static str),
    Finished(Box<Store>, io::Result<Outcome>),
}

enum Outcome {
    Session(Option<String>),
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

impl Drop for BackupPrompt {
    fn drop(&mut self) {
        self.password.text.zeroize();
        self.confirmation.text.zeroize();
    }
}

struct Operation {
    events: mpsc::Receiver<SessionEvent>,
    profiles: Vec<Profile>,
    config: serde_json::Map<String, Value>,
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
            gallery: assets::Gallery::for_preset(&profile.custom_background_image)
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
    preview: bool,
    _preview_data: Option<tempfile::TempDir>,
}

impl Desktop {
    fn open() -> Self {
        let preview = env::var_os("RIOT_SWITCHER_PREVIEW").is_some_and(|value| value == "1")
            || (cfg!(debug_assertions) && env::args_os().len() > 1);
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
            Ok(store) => (
                Some(store),
                if preview {
                    Status::Raw("Preview mode · sample accounts".into())
                } else {
                    Status::default()
                },
            ),
            Err(error) => {
                diagnostic("open data", Some(error.kind()));
                (
                    None,
                    Status::Raw(format!("Could not open Riot Switcher data. {error}")),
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
            preview,
            _preview_data: preview_data,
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
        let Some(assets) = &self.assets else { return };
        let Some(store) = &self.store else { return };
        // Drop queued startup results before an edit can replace the same files.
        self.wallpaper_results = None;
        let mut old = std::mem::take(&mut self.wallpapers);
        let mut pending = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for profile in store.profiles() {
            let path = &profile.custom_background_image;
            if path.is_empty() || !seen.insert(path) {
                continue;
            }
            let image = old
                .remove(path)
                .or_else(|| assets.preset_background(path).map(TrackedArtwork::new));
            if let Some(image) = image {
                self.wallpapers.insert(path.clone(), image);
            } else if startup && !assets.headless {
                pending.push(path.clone());
            } else if let Some(image) = Assets::local_background(&assets.cache, store.root(), path)
                && (!assets.headless || image.wait().is_ok())
            {
                self.wallpapers
                    .insert(path.clone(), TrackedArtwork::new(image));
            }
        }
        if !pending.is_empty()
            && let Some(waker) = self.waker.clone()
        {
            let (send, receive) = mpsc::channel();
            self.wallpaper_results = Some(receive);
            let root = store.root().to_owned();
            let cache = assets.cache.clone();
            thread::spawn(move || {
                for path in pending {
                    if let Some(image) = Assets::local_background(&cache, &root, &path) {
                        if send.send((path, image)).is_err() {
                            return;
                        }
                        waker();
                    }
                }
                drop(send);
                waker();
            });
        }
    }

    fn profiles(&self) -> &[Profile] {
        match &self.operation {
            Some(operation) => &operation.profiles,
            None => self.store.as_ref().map_or(&[], Store::profiles),
        }
    }

    fn config(&self, key: &str) -> &Value {
        if let Some(operation) = &self.operation {
            return operation.config.get(key).unwrap_or(&Value::Null);
        }
        self.store
            .as_ref()
            .map_or(&Value::Null, |store| store.config(key))
    }

    fn localizer(&self) -> language::Localizer {
        language::Localizer::new(self.config("SelectedLanguage").as_str().unwrap_or("en_US"))
    }

    fn set_config(&mut self, key: &str, value: Value) {
        if let Some(store) = &mut self.store
            && let Err(error) = store.set_config(key, value)
        {
            self.error(error);
        }
    }

    fn play(&mut self, cue: Cue) {
        if self.config("AppAudioEnabled").as_bool().unwrap_or(true) {
            // Borrow the style ID independently of the mixer so hover stays allocation-free.
            let config = self
                .operation
                .as_ref()
                .map(|op| op.config.get("UIStyle"))
                .unwrap_or_else(|| self.store.as_ref().map(|store| store.config("UIStyle")));
            self.audio.play(
                cue,
                config.and_then(Value::as_str).unwrap_or("league_client"),
            );
        }
    }

    fn error(&mut self, error: impl std::fmt::Display) {
        self.status = Status::Raw(error.to_string());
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
        if self.store.is_none() {
            return;
        }
        let mut profile = existing
            .and_then(|index| self.profiles().get(index).cloned())
            .unwrap_or_else(Profile::empty);
        // Resolve legacy inheritance when editing. New accounts always start on LIVE.
        profile.use_pbe = Some(
            profile.is_pbe(existing.is_some() && self.config("UsePbe").as_bool().unwrap_or(false)),
        );
        let preview = self.load_preset_preview(&profile.custom_background_image);
        self.editor = Editor::new(existing, profile);
        self.editor.preset_preview = preview;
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
        let (Some(action), Some(store)) = (self.delete_confirmation.take(), &mut self.store) else {
            return;
        };
        let result = match action {
            Deletion::One(index) => store.delete_profile(index),
            Deletion::All => store.delete_all_profiles().map(|_| ()),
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
            maintenance::clean_logs(store).map(Outcome::Message)
        });
    }

    fn change_vanguard(&mut self, start: bool) {
        if self.preview_blocks() {
            return;
        }
        self.run_operation("Updating the Vanguard service…", move |_, _| {
            maintenance::vanguard(start).map(Outcome::Message)
        });
    }

    fn move_selected(&mut self, index: usize, direction: isize) {
        let Some(target) = index.checked_add_signed(direction) else {
            return;
        };
        self.reorder(index, target);
    }

    fn reorder(&mut self, index: usize, target: usize) {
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
            _ => (1280.0, 720.0),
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
        self.play(Cue::Confirm);
        self.run_operation("Preparing session…", move |store, progress| {
            drop(watch);
            session::change(
                store,
                (!stop).then_some(target),
                trusted,
                &presence,
                progress,
            )
            .map(Outcome::Session)
        });
    }

    fn prepare_backup(&mut self, path: PathBuf, export: bool) {
        if self.preview_blocks() || self.operation.is_some() || self.store.is_none() {
            return;
        }
        let action = if export {
            BackupAction::Export
        } else {
            if let Err(error) = backup::check_format(&path) {
                self.error(error);
                return;
            }
            BackupAction::Restore
        };
        self.backup_prompt = Some(BackupPrompt {
            action,
            path,
            password: TextEdit::new("").secure(),
            confirmation: TextEdit::new("").secure(),
            validation_error: None,
        });
    }

    fn confirm_backup(&mut self) {
        let Some(prompt) = &mut self.backup_prompt else {
            return;
        };
        let validation_error = match prompt.action {
            BackupAction::Export
                if prompt.password.text.chars().count() < 8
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
        let path = prompt.path.clone();
        let action = prompt.action;
        let password = Zeroizing::new(std::mem::take(&mut prompt.password.text));
        self.run_operation("Preparing backup…", move |store, progress| match action {
            BackupAction::Export => {
                progress("Packing and encrypting account files…");
                backup::export(store, &path, &password)
                    .map(|count| Outcome::BackupCompleted(action, count))
            }
            BackupAction::Restore => {
                progress("Verifying and restoring account files…");
                backup::import(store, &path, &password)
                    .map(|count| Outcome::BackupCompleted(action, count))
            }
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
                let _ = sender.send(SessionEvent::Progress(message));
                waker();
            });
            if let Err(error) = &result {
                diagnostic(stage.get(), Some(error.kind()));
            }
            let _ = sender.send(SessionEvent::Finished(Box::new(store), result));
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
                Ok(SessionEvent::Progress(message)) => {
                    self.status = Status::Raw(message.into());
                    changed = true;
                }
                Ok(SessionEvent::Finished(mut store, result)) => {
                    self.operation = None;
                    match result {
                        Ok(Outcome::Session(owner)) => {
                            self.trusted_owner = owner;
                            self.status = match &self.trusted_owner {
                                Some(owner) => Status::Localized(
                                    "session-started",
                                    fluent_bundle::FluentArgs::from_iter([("name", owner.clone())]),
                                ),
                                None => Status::Localized(
                                    "session-stopped",
                                    fluent_bundle::FluentArgs::new(),
                                ),
                            };
                            if let Some(owner) = &self.trusted_owner
                                && let Err(error) = store.mark_opened(owner)
                            {
                                self.status = Status::Raw(format!(
                                    "{} · Could not save profile metadata. {error}",
                                    self.status.text(self.localizer())
                                ));
                            }
                            self.store = Some(*store);
                            self.start_watch();
                        }
                        Ok(Outcome::Message(message)) => {
                            self.store = Some(*store);
                            self.status = Status::Raw(message);
                            self.play(Cue::Confirm);
                        }
                        Ok(Outcome::BackupCompleted(action, count)) => {
                            self.store = Some(*store);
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
                            self.store = Some(*store);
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
            return false;
        }
        self.save_geometry();
        if !self.preview
            && let Some(store) = &self.store
            && let Err(error) = session::save_running(store, self.trusted_owner.as_deref())
        {
            diagnostic("save running session", Some(error.kind()));
            self.error(format!("Could not save the running session. {error}"));
            return false;
        }
        true
    }

    fn close(&mut self, tx: &mut Tx) -> CloseResponse {
        if !self.save_before_exit() {
            return CloseResponse::Defer;
        }
        if self.tray_available && self.config("CloseToTray").as_bool().unwrap_or(false) {
            self.wallpaper_results = None;
            self.wallpapers.clear();
            self.thumbnails.clear();
            self.editor.preset_preview = None;
            self.editor.artwork_audition = None;
            self.assets = None;
            self.audio = Audio::default();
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
#[test]
fn reopening_preview_discards_account_edits() {
    let mut desktop = Desktop::open_mode(true);
    let first = desktop.profiles()[0].display_name().to_owned();
    let second = desktop.profiles()[1].display_name().to_owned();
    desktop.reorder(0, 1);
    assert_eq!(desktop.profiles()[0].display_name(), second);
    drop(desktop);

    let fresh = Desktop::open_mode(true);
    assert_eq!(fresh.profiles()[0].display_name(), first);
    assert!(fresh.profiles().iter().any(|profile| !profile.is_pbe(true)));
    assert!(fresh.profiles().iter().any(|profile| profile.is_pbe(false)));
}

#[cfg(test)]
#[test]
fn new_accounts_start_live_even_with_legacy_pbe_enabled() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("UsePbe", json!(true));
    desktop.edit(None);
    assert_eq!(desktop.editor.profile.use_pbe, Some(false));
    desktop.save_editor();
    assert_eq!(desktop.profiles().last().unwrap().use_pbe, Some(false));
}

#[cfg(test)]
#[test]
fn gallery_image_completion_only_refreshes_the_view_if_artwork_can_be_drawn() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.setup(Arc::new(|| {}));
    desktop.wallpapers.clear();
    desktop.edit(None);
    let cache = &desktop.assets.as_ref().unwrap().cache;
    let damaged = cache.load(b"not an image".as_slice());
    assert!(damaged.wait().is_err());
    let valid =
        cache.load(assets::asset!("backgrounds/profiles_bg/valorant-astra.webp").as_slice());
    assert!(valid.wait().is_ok());

    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.update(|desktop, tx| {
        let (send, receive) = mpsc::channel();
        desktop.wallpaper_results = Some(receive);
        for (path, image, drawable) in [
            ("backgrounds/damaged.webp", damaged.clone(), false),
            ("backgrounds/valid.webp", valid.clone(), true),
        ] {
            send.send((path.to_owned(), image)).unwrap();
            assert_eq!(desktop.poll(0.0, tx), drawable, "startup result for {path}");
            assert_eq!(desktop.ready_wallpaper(path).is_some(), drawable);
            assert!(
                desktop.wallpaper_results.is_some(),
                "loader can still send results"
            );
        }
        let final_path = "backgrounds/final.webp";
        send.send((final_path.to_owned(), valid.clone())).unwrap();
        drop(send);
        assert!(desktop.poll(0.0, tx));
        assert!(desktop.ready_wallpaper(final_path).is_some());
        assert!(
            desktop.wallpaper_results.is_none(),
            "finished loader was retained"
        );
        assert!(!desktop.poll(0.0, tx));
        let path = "preset/valorant-astra.webp";
        for (image, drawable) in [(damaged, false), (valid, true)] {
            desktop.thumbnails.insert(
                path,
                TrackedArtwork {
                    image,
                    completion_seen: false,
                },
            );
            assert!(desktop.ready_thumbnail(path).is_none());
            assert_eq!(desktop.poll(0.0, tx), drawable);
            assert!(
                desktop.thumbnails[path].completion_seen,
                "completion must be recorded"
            );
            assert_eq!(desktop.ready_thumbnail(path).is_some(), drawable);
            assert!(!desktop.poll(0.0, tx), "completion must not refresh twice");
        }
        // A selected preset's full-size decode can finish after its thumbnail.
        let preview = desktop
            .assets
            .as_ref()
            .unwrap()
            .preset_background(path)
            .unwrap();
        assert!(preview.wait().is_ok());
        desktop.editor.preset_preview = Some(TrackedArtwork {
            image: preview,
            completion_seen: false,
        });
        assert!(desktop.poll(0.0, tx), "full-size preview did not refresh");
        assert!(
            desktop
                .editor
                .preset_preview
                .as_ref()
                .unwrap()
                .drawable()
                .is_some()
        );
        assert!(!desktop.poll(0.0, tx), "full-size preview refreshed twice");

        let path = "backgrounds/uploaded.webp";
        let mut artwork = desktop.editor.preset_preview.take().unwrap();
        artwork.completion_seen = false;
        desktop.wallpapers.insert(path.to_owned(), artwork);
        assert!(desktop.ready_wallpaper(path).is_none());
        assert!(desktop.poll(0.0, tx), "saved upload did not refresh");
        assert!(desktop.ready_wallpaper(path).is_some());
        assert!(!desktop.poll(0.0, tx), "saved upload refreshed twice");
    });
}

#[cfg(test)]
#[test]
fn gallery_requests_visible_and_keyboard_focused_thumbnails() {
    use assets::Gallery;
    use rune::accesskit::Action;

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.setup(Arc::new(|| {}));
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|desktop, tx| {
        assert!(desktop.thumbnails.is_empty());
        desktop.edit(None);
        tx.instant();
    });
    // Rune queues visibility notifications from the drawn frame for the next frame.
    runtime.frame(0.01);
    runtime.frame(0.02);
    let first_league = Gallery::League.presets().next().unwrap();
    let last_league = Gallery::League.presets().last().unwrap();
    runtime.update(|desktop, _| {
        assert!(desktop.thumbnails.contains_key(first_league));
        assert!(!desktop.thumbnails.contains_key(last_league));
    });
    assert!(runtime.accessibility_action("valorant", Action::Click, None));
    runtime.frame(0.03);
    runtime.frame(0.04);
    let first_agent = Gallery::Valorant.presets().next().unwrap();
    let last_artwork = Gallery::Valorant.presets().last().unwrap();
    runtime.update(|desktop, tx| {
        assert!(!desktop.thumbnails.contains_key(first_league));
        assert!(desktop.thumbnails.contains_key(first_agent));
        assert!(!desktop.thumbnails.contains_key(last_artwork));
        tx.focus(first_agent, true);
    });
    runtime.frame(0.05);
    runtime.key(KeyEvent::from(Key::End));
    runtime.frame(0.06);
    runtime.frame(0.07);
    assert_eq!(runtime.presented_focus_key(), Some(last_artwork));
    runtime.update(|desktop, _| {
        assert!(desktop.thumbnails.contains_key(last_artwork));
    });
}

#[cfg(test)]
#[test]
fn hiding_the_editor_releases_preset_artwork_until_reopened() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("CloseToTray", json!(true));
    desktop.tray_available = true;
    desktop.setup(Arc::new(|| {}));
    desktop.edit(None);
    let path = "preset/valorant-astra.webp";
    assert!(desktop.select_background(path));
    assert!(desktop.editor.preset_preview.is_some());
    desktop.editor.artwork_audition = Some("preset/valorant-breach.webp");
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.update(|desktop, tx| {
        assert!(matches!(desktop.close(tx), CloseResponse::Close));
        assert!(desktop.assets.is_none());
        assert!(desktop.editor.preset_preview.is_none());
        assert!(desktop.editor.artwork_audition.is_none());
        assert_eq!(desktop.editor.profile.custom_background_image, path);
        desktop.restore_view_assets();
        assert!(desktop.page == Page::Editor);
        assert_eq!(desktop.editor.profile.custom_background_image, path);
        assert!(desktop.editor.preset_preview.is_some());
        assert!(desktop.editor.artwork_audition.is_none());
    });
}

#[cfg(test)]
#[test]
fn pending_upload_survives_the_tray_and_saves_original_bytes() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("CloseToTray", json!(true));
    desktop.tray_available = true;
    desktop.setup(Arc::new(|| {}));
    desktop.edit(None);
    let preset = "preset/valorant-breach.webp";
    assert!(desktop.select_background(preset));
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/backgrounds/profiles_bg/valorant-astra.webp");
    desktop.upload_background(&source).unwrap();
    let image_id = desktop.editor.upload.as_ref().unwrap().preview.id();
    let original_bytes = fs::read(source).unwrap();

    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.update(|desktop, tx| {
        assert!(matches!(desktop.close(tx), CloseResponse::Close));
        desktop.restore_view_assets();
        assert!(desktop.page == Page::Editor);
        assert_eq!(desktop.editor.profile.custom_background_image, preset);
        assert!(desktop.editor.preset_preview.is_none());
        assert!(
            desktop
                .editor
                .upload
                .as_ref()
                .is_some_and(|upload| upload.preview.id() == image_id)
        );
        desktop.save_editor();
        assert!(desktop.page == Page::Accounts);
        assert!(desktop.editor.upload.is_none());
        let store = desktop.store.as_ref().unwrap();
        let saved = &store.profiles().last().unwrap().custom_background_image;
        let path = store.local_background(saved).unwrap().unwrap();
        assert_eq!(fs::read(path).unwrap(), original_bytes);
    });
}

#[cfg(test)]
#[test]
fn reselecting_a_preset_clears_the_audition_without_retracking_the_preview() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.setup(Arc::new(|| {}));
    desktop.wallpapers.clear();
    desktop.edit(None);
    let path = "preset/valorant-astra.webp";
    assert!(desktop.select_background(path));
    let preview = desktop.editor.preset_preview.as_mut().unwrap();
    assert!(preview.image.wait().is_ok());
    preview.completion_seen = false;
    desktop.editor.artwork_audition = Some("preset/valorant-breach.webp");
    assert!(desktop.select_background(path));
    assert!(desktop.editor.artwork_audition.is_none());
    assert!(
        !desktop
            .editor
            .preset_preview
            .as_ref()
            .unwrap()
            .completion_seen
    );
}

#[cfg(test)]
#[test]
fn saving_a_preset_reuses_its_full_size_preview() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.setup(Arc::new(|| {}));
    desktop.wallpapers.clear();
    desktop.edit(None);
    let path = "preset/valorant-astra.webp";
    assert!(desktop.select_background(path));
    // Use a distinct handle for the same art to detect an unexpected cache lookup on save.
    let image = desktop
        .assets
        .as_ref()
        .unwrap()
        .cache
        .load(assets::asset!("backgrounds/profiles_bg/valorant-astra.webp").as_slice());
    assert!(image.wait().is_ok());
    let id = image.id();
    let preview = desktop.editor.preset_preview.as_mut().unwrap();
    assert!(preview.image.id() != id);
    *preview = TrackedArtwork {
        image,
        completion_seen: false,
    };
    desktop.save_editor();
    assert!(desktop.page == Page::Accounts);
    assert!(
        desktop
            .ready_wallpaper(path)
            .is_some_and(|image| image.id() == id)
    );
}

#[cfg(test)]
#[test]
fn built_in_artwork_survives_tab_changes_and_reopens_in_its_gallery() {
    use assets::Gallery;

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.setup(Arc::new(|| {}));
    desktop.edit(None);
    assert!(desktop.show_gallery(Gallery::TwoXko));
    let path = "preset/2xko-ahri.webp";
    assert!(
        desktop
            .editor
            .gallery
            .presets()
            .any(|preset| preset == path)
    );
    assert!(desktop.thumbnails.is_empty());
    assert!(desktop.request_thumbnail(path).is_some());
    assert!(desktop.request_thumbnail(path).is_none());
    desktop.select_background(path);
    assert!(desktop.show_gallery(Gallery::Tft));
    assert!(desktop.thumbnails.is_empty());
    assert!(desktop.request_thumbnail(path).is_none());
    assert!(
        desktop
            .request_thumbnail("preset/tft-unshipped.webp")
            .is_none()
    );
    assert!(desktop.thumbnails.is_empty());
    desktop.save_editor();
    let saved = desktop.profiles().len() - 1;
    assert_eq!(desktop.profiles()[saved].custom_background_image, path);
    assert!(desktop.wallpapers.contains_key(path));
    desktop.edit(Some(saved));
    assert_eq!(desktop.editor.gallery, Gallery::TwoXko);
    assert!(
        desktop.editor.preset_preview.is_none(),
        "saved artwork is already tracked"
    );
    desktop.wallpapers.remove(path);
    desktop.edit(Some(saved));
    assert!(
        desktop.editor.preset_preview.is_some(),
        "a preset without a tracked wallpaper still needs a full-size preview"
    );
    assert!(!desktop.show_gallery(Gallery::TwoXko));
}

#[cfg(test)]
#[test]
fn shell_navigation_responds_to_enter_in_the_top_bar_and_rail() {
    for style in ["league_client", "tft"] {
        let mut desktop = Desktop::open_mode(true);
        desktop.set_config("AppAudioEnabled", json!(false));
        desktop.set_config("UIStyle", json!(style));
        let mut runtime =
            rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
        runtime.frame(0.0);
        runtime.window_focus(true);
        for (key, page, time) in [
            ("settings", Page::Settings, 0.01),
            ("add-account", Page::Editor, 0.03),
            ("accounts", Page::Accounts, 0.05),
        ] {
            runtime.update(|_, tx| tx.focus(key, true));
            runtime.frame(time);
            assert_eq!(runtime.presented_focus_key(), Some(key));
            runtime.key(KeyEvent::from(Key::Enter));
            runtime.frame(time + 0.01);
            runtime.update(|desktop, _| assert!(desktop.page == page, "{style}: {key}"));
            if page == Page::Editor {
                assert_eq!(runtime.presented_focus_key(), Some("account-name"));
            }
        }
    }
}

#[cfg(test)]
#[test]
fn keyboard_navigation_saves_artwork_on_the_existing_account() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    let directory = desktop.profiles()[0].directory_name.clone();
    let profile_count = desktop.profiles().len();
    let manage = format!("manage-{directory}");
    let artwork = assets::Gallery::Valorant.presets().next().unwrap();
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    let mut time = 0.0;
    for target in [
        manage.as_str(),
        "edit",
        "league-of-legends",
        artwork,
        "save-account",
    ] {
        let mut visited = std::collections::HashSet::new();
        while runtime.presented_focus_key() != Some(target) {
            assert!(
                visited.insert(runtime.presented_focus_key().map(str::to_owned)),
                "Tab cycled without reaching {target}"
            );
            runtime.key(KeyEvent::from(Key::Tab));
            time += 0.01;
            runtime.frame(time);
        }
        if target == "league-of-legends" {
            runtime.check_live_only(false);
            let commits = rune::commit_generation();
            runtime.key(KeyEvent::from(Key::Enter));
            time += 0.01;
            runtime.frame(time);
            assert_eq!(rune::commit_generation(), commits, "already-open gallery");
            assert_eq!(runtime.presented_focus_key(), Some("league-of-legends"));
            let commits = rune::commit_generation();
            runtime.key(KeyEvent::from(Key::Home));
            time += 0.01;
            runtime.frame(time);
            assert_eq!(rune::commit_generation(), commits, "Home on the first tab");
            assert_eq!(runtime.presented_focus_key(), Some("league-of-legends"));
            for key in [Key::Down, Key::Up] {
                runtime.key(KeyEvent::from(key));
                time += 0.01;
                runtime.frame(time);
                assert_eq!(runtime.presented_focus_key(), Some("league-of-legends"));
            }
            runtime.key(KeyEvent::from(Key::Right));
            time += 0.01;
            runtime.frame(time);
            assert_eq!(runtime.presented_focus_key(), Some("valorant"));
            runtime
                .update(|desktop, _| assert_eq!(desktop.editor.gallery, assets::Gallery::League));
        }
        runtime.key(KeyEvent::from(Key::Enter));
        time += 0.01;
        runtime.frame(time);
        if target == "edit" {
            assert_eq!(runtime.presented_focus_key(), Some("account-name"));
        }
    }
    assert_eq!(runtime.presented_focus_key(), Some(manage.as_str()));
    runtime.update(|desktop, _| {
        assert!(desktop.page == Page::Accounts);
        assert_eq!(desktop.profiles().len(), profile_count);
        assert_eq!(desktop.profiles()[0].directory_name, directory);
        assert_eq!(desktop.profiles()[0].custom_background_image, artwork);
    });
}

#[cfg(test)]
#[test]
fn reselecting_the_saved_text_size_does_not_rewrite_settings() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("TextScale", json!(1.25));
    let path = desktop
        .store
        .as_ref()
        .unwrap()
        .root()
        .join("data/configs.json");
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    let modified = || fs::metadata(&path).unwrap().modified().unwrap();
    let before = modified();
    desktop.page = Page::Settings;
    desktop.settings_tab = ui::SettingsTab::Appearance;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("TextScale", true));
    runtime.frame(0.01);
    for (id, scale, time) in [("125", 1.25, 0.02), ("150", 1.5, 0.04)] {
        assert_eq!(runtime.presented_focus_key(), Some("TextScale"));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(time);
        runtime.resolve_popup(Some(id)).unwrap();
        runtime.frame(time + 0.01);
        runtime.update(|desktop, _| assert_eq!(desktop.config("TextScale"), &json!(scale)));
        assert_eq!(modified() == before, id == "125", "persistence for {id}%");
    }
}

#[cfg(test)]
#[test]
fn settings_color_mode_menu_opens_with_enter_without_changing_selection() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("UIStyle", json!("tft"));
    desktop.set_config("ThemeMode", json!("dark"));
    let config_path = desktop
        .store
        .as_ref()
        .unwrap()
        .root()
        .join("data/configs.json");
    fs::OpenOptions::new()
        .write(true)
        .open(&config_path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    let last_write = || fs::metadata(&config_path).unwrap().modified().unwrap();
    let original = last_write();
    desktop.page = Page::Settings;
    desktop.settings_tab = ui::SettingsTab::Appearance;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("ThemeMode", true));
    runtime.frame(0.01);
    assert_eq!(runtime.presented_focus_key(), Some("ThemeMode"));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.02);
    assert!(
        runtime.popup_menu().is_some(),
        "Enter did not open the picker"
    );
    runtime.resolve_popup(None).unwrap();
    runtime.update(|desktop, _| assert_eq!(desktop.config("ThemeMode"), &json!("dark")));
    runtime.frame(0.03);
    assert_eq!(runtime.presented_focus_key(), Some("ThemeMode"));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.04);
    runtime.resolve_popup(Some("dark")).unwrap();
    runtime.frame(0.05);
    assert_eq!(
        last_write(),
        original,
        "already-saved color mode was written"
    );
    assert_eq!(runtime.presented_focus_key(), Some("ThemeMode"));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.06);
    runtime.resolve_popup(Some("light")).unwrap();
    runtime.update(|desktop, _| assert_eq!(desktop.config("ThemeMode"), &json!("light")));
    assert_ne!(last_write(), original, "new color mode was not written");
}

#[cfg(test)]
#[test]
fn editor_announces_the_inherited_launch_channel_without_overriding_it() {
    use rune::accesskit::{Role, Toggled};

    for default_pbe in [false, true] {
        let mut desktop = Desktop::open_mode(true);
        desktop.set_config("AppAudioEnabled", json!(false));
        desktop.set_config("UsePbe", json!(default_pbe));
        desktop.edit(Some(0));
        desktop.editor.profile.use_pbe = None;
        let mut runtime =
            rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
        runtime.frame(0.0);
        let tree = runtime.accessibility_tree();
        let selected: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, node)| {
                node.role() == Role::RadioButton && node.toggled() == Some(Toggled::True)
            })
            .map(|(_, node)| node.author_id())
            .collect();
        let key = if default_pbe { "pbe" } else { "live" };
        assert_eq!(selected, [Some(key)]);
        runtime.update(|desktop, tx| {
            assert_eq!(desktop.editor.profile.use_pbe, None);
            tx.focus(key, true);
        });
        runtime.window_focus(true);
        runtime.frame(0.01);
        assert_eq!(runtime.presented_focus_key(), Some(key));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(0.02);
        runtime.update(|desktop, _| assert_eq!(desktop.editor.profile.use_pbe, Some(default_pbe)));
        runtime.frame(0.03);
        let generation = rune::commit_generation();
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(0.04);
        assert_eq!(rune::commit_generation(), generation, "reselected {key}");
        assert_eq!(runtime.presented_focus_key(), Some(key));
    }
}

#[cfg(test)]
#[test]
fn reselecting_a_shared_settings_source_does_not_rewrite_settings() {
    use crate::preferences::RIOT_SOURCE;

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    let source = desktop.profiles()[0].directory_name.clone();
    desktop.set_config(RIOT_SOURCE, json!(source));
    let path = desktop
        .store
        .as_ref()
        .unwrap()
        .root()
        .join("data/configs.json");
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    let modified = || fs::metadata(&path).unwrap().modified().unwrap();
    let before = modified();
    desktop.page = Page::Settings;
    desktop.settings_tab = ui::SettingsTab::Sync;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus(RIOT_SOURCE, true));
    runtime.frame(0.01);
    let selected = format!("profile:{source}");
    for (id, expected, time) in [
        (selected.as_str(), source.as_str(), 0.02),
        ("none", "", 0.04),
    ] {
        assert_eq!(runtime.presented_focus_key(), Some(RIOT_SOURCE));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(time);
        runtime.resolve_popup(Some(id)).unwrap();
        runtime.frame(time + 0.01);
        runtime
            .update(|desktop, _| assert_eq!(desktop.config(RIOT_SOURCE).as_str(), Some(expected)));
        assert_eq!(modified() == before, id == selected);
    }
}

#[cfg(test)]
#[test]
fn league_source_picker_can_replace_and_clear_a_legacy_name() {
    use crate::preferences::{LEAGUE_SOURCE, source_profile};

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    let profile = &desktop.profiles()[0];
    let directory = profile.directory_name.clone();
    let legacy_name = profile.profile_name.clone();
    desktop.set_config("SharedSettingsSourceProfile", json!(legacy_name));
    assert!(desktop.config(LEAGUE_SOURCE).is_null());
    assert_eq!(
        source_profile(desktop.store.as_ref().unwrap(), LEAGUE_SOURCE)
            .unwrap()
            .directory_name,
        directory
    );

    desktop.page = Page::Settings;
    desktop.settings_tab = ui::SettingsTab::Sync;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus(LEAGUE_SOURCE, true));
    runtime.frame(0.01);
    let selected = format!("profile:{directory}");
    for (id, expected, time) in [
        (selected.as_str(), directory.as_str(), 0.02),
        ("none", "", 0.04),
    ] {
        assert_eq!(runtime.presented_focus_key(), Some(LEAGUE_SOURCE));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(time);
        runtime.resolve_popup(Some(id)).unwrap();
        runtime.frame(time + 0.01);
        runtime.update(|desktop, _| {
            assert_eq!(desktop.config(LEAGUE_SOURCE).as_str(), Some(expected));
            assert_eq!(
                desktop.config("SharedSettingsSourceProfile").as_str(),
                Some(legacy_name.as_str())
            );
            let effective = source_profile(desktop.store.as_ref().unwrap(), LEAGUE_SOURCE);
            assert_eq!(
                effective.map(|profile| profile.directory_name.as_str()),
                (!expected.is_empty()).then_some(expected)
            );
        });
    }
}

#[cfg(test)]
#[test]
fn keyboard_dismisses_the_backup_password_prompt_without_starting_a_backup() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.page = Page::Settings;
    desktop.settings_tab = ui::SettingsTab::Data;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("export-backup", true));
    runtime.frame(0.01);
    for (target, key, time) in [
        ("password", Key::Escape, 0.02),
        ("cancel", Key::Enter, 0.05),
    ] {
        runtime.update(|desktop, _| {
            desktop.backup_prompt = Some(BackupPrompt {
                action: BackupAction::Export,
                path: PathBuf::new(),
                password: TextEdit::new("").secure(),
                confirmation: TextEdit::new("").secure(),
                validation_error: None,
            });
        });
        runtime.frame(time);
        runtime.update(|_, tx| tx.focus(target, true));
        runtime.frame(time + 0.01);
        assert_eq!(runtime.presented_focus_key(), Some(target));
        runtime.key(KeyEvent::from(key));
        runtime.frame(time + 0.02);
        runtime.update(|desktop, _| {
            assert!(
                desktop.backup_prompt.is_none(),
                "{target} did not dismiss the prompt"
            );
            assert!(desktop.operation.is_none());
        });
        assert_eq!(runtime.presented_focus_key(), Some("export-backup"));
    }
}

#[cfg(test)]
#[test]
fn backup_confirmation_buttons_validate_empty_passwords_with_enter() {
    for (action, button) in [
        (BackupAction::Export, "export"),
        (BackupAction::Restore, "restore"),
    ] {
        let mut desktop = Desktop::open_mode(true);
        desktop.set_config("AppAudioEnabled", json!(false));
        desktop.page = Page::Settings;
        desktop.settings_tab = ui::SettingsTab::Data;
        desktop.set_config("SelectedLanguage", json!("es_ES"));
        desktop.status = Status::Raw("Previous account status".into());
        desktop.backup_prompt = Some(BackupPrompt {
            action,
            path: PathBuf::new(),
            password: TextEdit::new("").secure(),
            confirmation: TextEdit::new("").secure(),
            validation_error: None,
        });
        let mut runtime =
            rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
        runtime.frame(0.0);
        runtime.window_focus(true);
        runtime.update(|_, tx| tx.focus(button, true));
        runtime.frame(0.01);
        assert_eq!(runtime.presented_focus_key(), Some(button));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(0.02);
        runtime.update(|desktop, _| {
            assert!(
                matches!(&desktop.status, Status::Raw(message) if message == "Previous account status"),
                "{button} replaced unrelated status"
            );
            let prompt = desktop.backup_prompt.as_ref().unwrap();
            let expected = if button == "export" {
                "backup-passwords-must-match"
            } else {
                "backup-password-required"
            };
            assert_eq!(prompt.validation_error, Some(expected));
            assert!(desktop.operation.is_none());
        });
        let expected = if button == "export" {
            "Escribe la misma contraseña en ambos campos. Usa al menos ocho caracteres."
        } else {
            "Escribe la contraseña de la copia de seguridad."
        };
        let tree = runtime.accessibility_tree();
        assert!(tree.nodes.iter().any(|(_, node)| {
            node.role() == rune::accesskit::Role::Alert
                && node.live() == Some(rune::accesskit::Live::Assertive)
                && (node.label() == Some(expected) || node.value() == Some(expected))
        }));
        let fields: &[&str] = if button == "export" {
            &["password", "confirm-password"]
        } else {
            &["password"]
        };
        for field in fields {
            let (_, input) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.author_id() == Some(*field))
                .unwrap();
            assert_eq!(
                input.description(),
                Some(expected),
                "description for {field}"
            );
        }
        assert_eq!(runtime.presented_focus_key(), Some(button));
        runtime.key(KeyEvent::from(Key::Escape));
        runtime.frame(0.03);
        runtime.update(|desktop, _| {
            assert!(desktop.backup_prompt.is_none());
            assert!(matches!(&desktop.status, Status::Raw(message) if message == "Previous account status"));
        });
    }
}

#[cfg(test)]
#[test]
fn keyboard_can_open_and_cancel_both_backup_pickers() {
    use rune::FileDialogKind;

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.page = Page::Settings;
    desktop.settings_tab = ui::SettingsTab::Data;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    for (key, expected, time) in [
        ("export-backup", FileDialogKind::Save, 0.01),
        ("import-backup", FileDialogKind::Open, 0.04),
    ] {
        runtime.update(|_, tx| tx.focus(key, true));
        runtime.frame(time);
        assert_eq!(runtime.presented_focus_key(), Some(key));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(time + 0.01);
        assert_eq!(runtime.file_dialog().map(|(kind, _)| kind), Some(expected));
        runtime.resolve_file_dialog(None).unwrap();
        runtime.frame(time + 0.02);
        assert!(runtime.file_dialog().is_none());
        assert_eq!(runtime.presented_focus_key(), Some(key));
        runtime.update(|desktop, _| {
            assert!(desktop.backup_prompt.is_none());
            assert!(desktop.operation.is_none());
        });
    }
}

#[cfg(test)]
#[test]
fn keyboard_can_open_and_cancel_the_riot_client_folder_picker() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.page = Page::Settings;
    let original = desktop.config("RiotClientLocation").clone();
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("select-riot-client", true));
    runtime.frame(0.01);
    assert_eq!(runtime.presented_focus_key(), Some("select-riot-client"));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.02);
    assert!(runtime.file_dialog().is_some());
    runtime.resolve_file_dialog(None).unwrap();
    runtime.frame(0.03);
    assert!(runtime.file_dialog().is_none());
    assert_eq!(runtime.presented_focus_key(), Some("select-riot-client"));
    runtime.update(|desktop, _| assert_eq!(desktop.config("RiotClientLocation"), &original));
}

#[cfg(test)]
#[test]
fn keyboard_channel_choices_keep_profile_and_settings_independent() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("UsePbe", json!(false));
    let config_path = desktop
        .store
        .as_ref()
        .unwrap()
        .root()
        .join("data/configs.json");
    fs::OpenOptions::new()
        .write(true)
        .open(&config_path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH)
        .unwrap();
    let modified = || fs::metadata(&config_path).unwrap().modified().unwrap();
    let before = modified();
    desktop.page = Page::Settings;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("live", true));
    runtime.frame(0.01);
    assert_eq!(runtime.presented_focus_key(), Some("live"));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.015);
    assert_eq!(runtime.presented_focus_key(), Some("live"));
    assert_eq!(modified(), before, "reselecting Live rewrote Settings");
    runtime.key(KeyEvent::from(Key::Right));
    runtime.frame(0.02);
    assert_eq!(runtime.presented_focus_key(), Some("pbe"));
    assert_ne!(modified(), before, "selecting PBE did not write Settings");
    let tree = runtime.accessibility_tree();
    let (_, group) = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == Role::RadioGroup && node.label() == Some("Channel for older accounts")
        })
        .expect("Channel for older accounts radio group");
    assert_eq!(group.children().len(), 2);
    for id in group.children() {
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(node_id, _)| node_id == id)
            .unwrap();
        assert_eq!(node.role(), Role::RadioButton);
        assert_eq!(
            node.toggled(),
            Some(if node.author_id() == Some("pbe") {
                Toggled::True
            } else {
                Toggled::False
            })
        );
    }
    runtime.update(|desktop, _| {
        assert_eq!(desktop.config("UsePbe"), &json!(true));
        desktop.edit(None);
        assert_eq!(desktop.editor.profile.use_pbe, Some(false));
    });
    runtime.frame(0.03);
    runtime.update(|_, tx| tx.focus("pbe", true));
    runtime.frame(0.04);
    assert_eq!(runtime.presented_focus_key(), Some("pbe"));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.05);
    runtime.update(|desktop, _| {
        assert_eq!(desktop.editor.profile.use_pbe, Some(true));
        assert_eq!(desktop.config("UsePbe"), &json!(true));
    });
    runtime.key(KeyEvent::from(Key::Left));
    runtime.frame(0.06);
    assert_eq!(runtime.presented_focus_key(), Some("live"));
    runtime.update(|desktop, _| {
        assert_eq!(desktop.editor.profile.use_pbe, Some(false));
        assert_eq!(desktop.config("UsePbe"), &json!(true));
    });
    use rune::accesskit::{Role, Toggled};
    let tree = runtime.accessibility_tree();
    let (_, group) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::RadioGroup && node.label() == Some("Launch channel"))
        .expect("Launch channel radio group");
    assert_eq!(group.children().len(), 2);
    for (id, channel) in group.children().iter().zip(["live", "pbe"]) {
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(node_id, _)| node_id == id)
            .unwrap();
        assert_eq!(node.role(), Role::RadioButton);
        assert_eq!(node.author_id(), Some(channel));
        assert_eq!(
            node.toggled(),
            Some(if channel == "live" {
                Toggled::True
            } else {
                Toggled::False
            })
        );
    }
}

#[cfg(test)]
#[test]
fn settings_switch_toggles_with_enter_and_keeps_focus() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("CloseToTray", json!(false));
    desktop.page = Page::Settings;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("CloseToTray", true));
    runtime.frame(0.01);
    for (enabled, time) in [(true, 0.02), (false, 0.03)] {
        assert_eq!(runtime.presented_focus_key(), Some("CloseToTray"));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(time);
        runtime.update(|desktop, _| assert_eq!(desktop.config("CloseToTray"), &json!(enabled)));
    }
    assert_eq!(runtime.presented_focus_key(), Some("CloseToTray"));
}

#[cfg(test)]
#[test]
fn settings_keyboard_can_select_an_accent_color() {
    use rune::accesskit::{Role, Toggled};

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("UIStyle", json!("clean"));
    desktop.set_config("AccentColor", json!("unknown-accent"));
    desktop.show(Page::Settings);
    desktop.settings_tab = ui::SettingsTab::Appearance;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    let tree = runtime.accessibility_tree();
    let (_, white) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::RadioButton && node.author_id() == Some("white"))
        .expect("White accent swatch");
    assert_eq!(white.toggled(), Some(Toggled::True));
    runtime.update(|desktop, tx| {
        assert_eq!(desktop.config("AccentColor"), &json!("unknown-accent"));
        tx.focus("blue", true);
    });
    runtime.frame(0.01);
    assert_eq!(runtime.presented_focus_key(), Some("blue"));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.02);
    assert_eq!(runtime.presented_focus_key(), Some("blue"));
    runtime.update(|desktop, _| assert_eq!(desktop.config("AccentColor").as_str(), Some("blue")));
    runtime.key(KeyEvent::from(Key::Right));
    runtime.frame(0.03);
    assert_eq!(runtime.presented_focus_key(), Some("green"));
    runtime.check_live_only(false);
    let commits = rune::commit_generation();
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.04);
    assert_eq!(
        rune::commit_generation(),
        commits,
        "already-selected accent"
    );
    assert_eq!(runtime.presented_focus_key(), Some("green"));
    runtime.update(|desktop, _| assert_eq!(desktop.config("AccentColor").as_str(), Some("green")));
    let tree = runtime.accessibility_tree();
    let group = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::RadioGroup && node.label() == Some("Accent color"))
        .expect("Accent color radio group");
    assert_eq!(group.1.children().len(), 10);
    for id in group.1.children() {
        let (_, swatch) = tree
            .nodes
            .iter()
            .find(|(node_id, _)| node_id == id)
            .unwrap();
        assert_eq!(swatch.role(), Role::RadioButton);
        assert_eq!(
            swatch.toggled(),
            Some(if swatch.author_id() == Some("green") {
                Toggled::True
            } else {
                Toggled::False
            })
        );
    }
}

#[cfg(test)]
#[test]
fn settings_keyboard_activation_keeps_focus_when_theme_changes_layout() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("UIStyle", json!("league_client"));
    desktop.page = Page::Settings;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    for (key, time) in [("settings-appearance", 0.01), ("tft", 0.03)] {
        runtime.update(|_, tx| tx.focus(key, true));
        runtime.frame(time);
        assert_eq!(runtime.presented_focus_key(), Some(key));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(time + 0.01);
        assert_eq!(runtime.presented_focus_key(), Some(key));
    }
    runtime.update(|desktop, _| assert_eq!(desktop.config("UIStyle"), &json!("tft")));
    runtime.key(KeyEvent::from(Key::Right));
    runtime.frame(0.05);
    assert_eq!(runtime.presented_focus_key(), Some("2xko"));
    runtime.update(|desktop, _| assert_eq!(desktop.config("UIStyle"), &json!("2xko")));
    runtime.key(KeyEvent::from(Key::Tab));
    runtime.frame(0.06);
    assert_eq!(runtime.presented_focus_key(), Some("ThemeMode"));
    let mut back = KeyEvent::from(Key::Tab);
    back.mods.shift = true;
    runtime.key(back);
    runtime.frame(0.07);
    assert_eq!(runtime.presented_focus_key(), Some("2xko"));
}

#[cfg(test)]
#[test]
fn reselecting_the_current_theme_does_not_rebuild_the_view() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("UIStyle", json!("tft"));
    desktop.show(Page::Settings);
    desktop.settings_tab = ui::SettingsTab::Appearance;
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("tft", true));
    runtime.frame(0.01);
    assert_eq!(runtime.presented_focus_key(), Some("tft"));
    runtime.check_live_only(false);
    let commits = rune::commit_generation();
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.02);
    assert_eq!(rune::commit_generation(), commits);
    assert_eq!(runtime.presented_focus_key(), Some("tft"));
}

#[cfg(test)]
#[test]
fn a_corrupt_replacement_keeps_the_pending_upload_and_allows_retry() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.setup(Arc::new(|| {}));
    desktop.edit(None);
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/backgrounds/profiles_bg/valorant-astra.webp");
    desktop.upload_background(&source).unwrap();
    let original = desktop.editor.upload.as_ref().unwrap();
    let image_id = original.preview.id();
    let original_bytes = fs::read(&source).unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let corrupt = fixture.path().join("broken.webp");
    fs::write(&corrupt, b"not a WebP").unwrap();

    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("upload-background", true));
    runtime.frame(0.01);
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.02);
    assert!(runtime.file_dialog().is_some());
    runtime.resolve_file_dialog(Some(corrupt)).unwrap();
    runtime.frame(0.03);
    assert!(runtime.file_dialog().is_none());
    assert_eq!(runtime.presented_focus_key(), Some("upload-background"));
    runtime.update(|desktop, _| {
        assert!(matches!(&desktop.status, Status::Raw(message) if !message.is_empty()));
        let upload = desktop.editor.upload.as_ref().unwrap();
        assert_eq!(upload.preview.id(), image_id);
        assert_eq!(upload.bytes, original_bytes);
    });

    let replacement = source.with_file_name("valorant-breach.webp");
    let replacement_bytes = fs::read(&replacement).unwrap();
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.04);
    assert!(runtime.file_dialog().is_some());
    runtime.resolve_file_dialog(Some(replacement)).unwrap();
    runtime.frame(0.05);
    assert_eq!(runtime.presented_focus_key(), Some("upload-background"));
    runtime.update(|desktop, _| {
        let upload = desktop.editor.upload.as_ref().unwrap();
        assert_ne!(upload.preview.id(), image_id);
        assert_eq!(upload.bytes, replacement_bytes);
        assert!(matches!(&desktop.status, Status::Raw(message) if message.is_empty()));
    });
}

#[cfg(test)]
#[test]
fn reselecting_the_original_preset_replaces_a_pending_upload() {
    use assets::Gallery;

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.setup(Arc::new(|| {}));
    desktop.edit(None);
    let preset = Gallery::League.presets().next().unwrap();
    desktop.select_background(preset);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/backgrounds/profiles_bg/valorant-astra.webp");
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("upload-background", true));
    runtime.frame(0.01);
    for (time, choice) in [(0.02, None), (0.04, Some(fixture))] {
        assert_eq!(runtime.presented_focus_key(), Some("upload-background"));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(time);
        assert!(runtime.file_dialog().is_some());
        let picked = choice.is_some();
        runtime.resolve_file_dialog(choice).unwrap();
        runtime.frame(time + 0.01);
        assert!(runtime.file_dialog().is_none());
        runtime.update(|desktop, _| {
            assert_eq!(desktop.editor.upload.is_some(), picked);
            assert_eq!(desktop.editor.preset_preview.is_some(), !picked);
            assert_eq!(desktop.editor.profile.custom_background_image, preset);
        });
    }
    runtime.update(|desktop, tx| {
        assert!(desktop.show_gallery(Gallery::Valorant));
        tx.focus("background-preview", true);
    });
    runtime.frame(0.06);
    assert_eq!(runtime.presented_focus_key(), Some("background-preview"));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.07);
    assert_eq!(
        runtime.presented_focus_key(),
        Gallery::Valorant.presets().next()
    );
    runtime.update(|desktop, tx| {
        assert_eq!(desktop.editor.gallery, Gallery::Valorant);
        assert!(desktop.editor.upload.is_some());
        assert_eq!(desktop.editor.profile.custom_background_image, preset);
        assert!(desktop.show_gallery(Gallery::League));
        tx.focus(preset, true);
    });
    runtime.frame(0.08);
    assert_eq!(runtime.presented_focus_key(), Some(preset));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.09);
    runtime.update(|desktop, _| {
        assert!(desktop.editor.upload.is_none());
        assert!(desktop.editor.preset_preview.is_some());
        assert_eq!(desktop.editor.profile.custom_background_image, preset);
    });
}

#[cfg(test)]
#[test]
fn holding_enter_or_reselecting_artwork_does_not_rebuild_the_view() {
    use rune::{PhysicalInput, PhysicalKeyCode};

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.edit(None);
    let artwork = assets::Gallery::League.presets().next().unwrap();
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus(artwork, true));
    runtime.frame(0.01);
    assert_eq!(runtime.presented_focus_key(), Some(artwork));
    runtime.key_with(KeyEvent::from(Key::Enter), PhysicalKeyCode::Enter, None);
    runtime.frame(0.02);
    runtime.check_live_only(false);
    let commits = rune::commit_generation();
    runtime.physical_key_input(
        PhysicalInput::Key {
            key: PhysicalKeyCode::Enter,
            mods: Default::default(),
            pressed: true,
            repeat: true,
            text: None,
            consumed_mods: Default::default(),
        },
        KeyEvent::from(Key::Enter),
        None,
    );
    runtime.frame(0.03);
    assert_eq!(rune::commit_generation(), commits, "held Enter");
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.04);
    assert_eq!(rune::commit_generation(), commits, "reselecting artwork");
    assert_eq!(runtime.presented_focus_key(), Some(artwork));
    runtime.key(KeyEvent::from(Key::Right));
    runtime.frame(0.05);
    assert_ne!(runtime.presented_focus_key(), Some(artwork));
    runtime.key(KeyEvent::from(Key::Left));
    runtime.frame(0.06);
    assert_eq!(runtime.presented_focus_key(), Some(artwork));
    let commits = rune::commit_generation();
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.07);
    assert_eq!(
        rune::commit_generation(),
        commits,
        "reselecting after refocus"
    );
    runtime.update(|desktop, _| {
        assert_eq!(desktop.editor.profile.custom_background_image, artwork);
    });
}

#[cfg(test)]
#[test]
fn artwork_arrows_follow_rows_including_a_partial_last_row() {
    for (scale, columns) in [(1.0, 4), (2.0, 2)] {
        let mut desktop = Desktop::open_mode(true);
        desktop.set_config("AppAudioEnabled", json!(false));
        desktop.set_config("TextScale", json!(scale));
        desktop.edit(None);
        let tiles: Vec<_> = desktop.editor.gallery.presets().collect();
        let last = tiles.len() - 1;
        let last_row = last - last % columns;
        assert!(last % columns < columns - 1);
        let mut runtime =
            rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
        runtime.frame(0.0);
        runtime.window_focus(true);
        runtime.update(|_, tx| tx.focus(tiles[columns - 1], true));
        runtime.frame(0.01);
        assert_eq!(runtime.presented_focus_key(), Some(tiles[columns - 1]));
        runtime.check_live_only(false);
        for (key, expected, time) in [
            (Key::Right, columns - 1, 0.02),
            (Key::Down, columns * 2 - 1, 0.03),
            (Key::Home, 0, 0.04),
            (Key::Down, columns, 0.05),
            (Key::Left, columns, 0.06),
            (Key::Up, 0, 0.07),
            (Key::End, last, 0.08),
            (Key::Up, last - columns, 0.09),
            (Key::Right, last_row - 1, 0.10),
            (Key::Down, last, 0.11),
            (Key::Down, last, 0.12),
        ] {
            let stays_put = runtime.presented_focus_key() == Some(tiles[expected]);
            let commits = rune::commit_generation();
            runtime.key(KeyEvent::from(key));
            runtime.frame(time);
            assert_eq!(runtime.presented_focus_key(), Some(tiles[expected]));
            if stays_put {
                assert_eq!(rune::commit_generation(), commits, "unchanged grid focus");
            }
        }
    }
}

#[cfg(test)]
#[test]
fn card_artwork_preview_falls_back_when_a_saved_upload_cannot_decode() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.setup(Arc::new(|| {}));
    desktop.edit(None);
    let stored = "backgrounds/damaged.webp";
    desktop.select_background(stored);
    let cache = &desktop.assets.as_ref().unwrap().cache;
    let damaged = cache.load(b"not an image".as_slice());
    assert!(damaged.wait().is_err());
    let valid =
        cache.load(assets::asset!("backgrounds/profiles_bg/valorant-astra.webp").as_slice());
    assert!(valid.wait().is_ok());
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    for (time, image, caption) in [
        (0.0, damaged, "Default image"),
        (0.01, valid, "Uploaded image"),
    ] {
        runtime.update(|desktop, _| {
            desktop
                .wallpapers
                .insert(stored.to_owned(), TrackedArtwork::new(image));
        });
        runtime.frame(time);
        let tree = runtime.accessibility_tree();
        let (_, preview) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some("background-preview"))
            .unwrap();
        assert_eq!(preview.description(), Some(caption));
    }
    runtime.update(|desktop, _| {
        assert_eq!(desktop.editor.profile.custom_background_image, stored);
    });
}

#[cfg(test)]
#[test]
fn card_artwork_preview_exposes_the_displayed_caption() {
    use rune::accesskit::Role;

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.edit(None);
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    let chosen = "preset/valorant-astra.webp";
    let audition = "preset/valorant-breach.webp";
    for (time, selection, focused, ready, caption) in [
        (0.0, "", None, false, "Default image"),
        (0.01, chosen, None, false, "Astra"),
        (0.02, chosen, Some(audition), false, "Astra"),
        (0.03, chosen, Some(audition), true, "Breach"),
    ] {
        runtime.update(|desktop, _| {
            desktop.select_background(selection);
            if ready {
                desktop.setup(Arc::new(|| {}));
                let image = desktop
                    .assets
                    .as_ref()
                    .unwrap()
                    .thumbnail(assets::Gallery::Valorant, audition)
                    .unwrap();
                assert!(image.wait().is_ok());
                desktop
                    .thumbnails
                    .insert(audition, TrackedArtwork::new(image));
            }
            desktop.editor.artwork_audition = focused;
        });
        runtime.frame(time);
        let tree = runtime.accessibility_tree();
        let (_, preview) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some("background-preview"))
            .unwrap();
        assert_eq!(preview.role(), Role::Button);
        assert_eq!(preview.label(), Some("Choose an account background"));
        assert_eq!(preview.description(), Some(caption));
    }
}

#[cfg(test)]
#[test]
fn settings_announces_active_tab_and_panel_in_both_layouts() {
    use rune::accesskit::{Action, Orientation, Role};

    for (style, orientation, next, cross_axis) in [
        (
            "league_client",
            Orientation::Vertical,
            Key::Down,
            Key::Right,
        ),
        ("tft", Orientation::Horizontal, Key::Right, Key::Down),
    ] {
        let mut desktop = Desktop::open_mode(true);
        desktop.set_config("AppAudioEnabled", json!(false));
        desktop.set_config("UIStyle", json!(style));
        desktop.show(Page::Settings);
        let mut runtime =
            rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
        runtime.frame(0.0);
        runtime.window_focus(true);
        runtime.update(|_, tx| tx.focus("settings-general", true));
        runtime.frame(0.01);
        runtime.key(KeyEvent::from(cross_axis));
        runtime.frame(0.02);
        assert_eq!(runtime.presented_focus_key(), Some("settings-general"));
        runtime.check_live_only(false);
        let commits = rune::commit_generation();
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(0.025);
        assert_eq!(runtime.presented_focus_key(), Some("settings-general"));
        assert_eq!(
            rune::commit_generation(),
            commits,
            "{style}: reselected tab"
        );
        for active in ["settings-general", "settings-appearance"] {
            let tree = runtime.accessibility_tree();
            let tabs = tree
                .nodes
                .iter()
                .find(|(_, node)| node.role() == Role::TabList)
                .expect("Settings tab list");
            let panel = tree
                .nodes
                .iter()
                .find(|(_, node)| node.role() == Role::TabPanel)
                .expect("Settings panel");
            assert_eq!(tabs.1.orientation(), Some(orientation));
            let mut selected = Vec::new();
            for tab_id in tabs.1.children() {
                let (_, tab) = tree.nodes.iter().find(|(id, _)| id == tab_id).unwrap();
                assert_eq!(tab.role(), Role::Tab);
                assert_eq!(tab.toggled(), None);
                if tab.is_selected() == Some(true) {
                    selected.push(tab.author_id().unwrap());
                    assert_eq!(tab.controls(), &[panel.0]);
                    assert_eq!(panel.1.label(), tab.label());
                }
            }
            assert_eq!(selected, [active]);
            if active == "settings-general" {
                runtime.key(KeyEvent::from(next.clone()));
                runtime.frame(0.03);
                assert_eq!(runtime.presented_focus_key(), Some("settings-appearance"));
            }
        }
        assert!(runtime.accessibility_action("settings-general", Action::Click, None));
        runtime.frame(0.04);
        runtime.update(|desktop, _| assert!(desktop.settings_tab == ui::SettingsTab::General));
    }
}

#[cfg(test)]
#[test]
fn artwork_gallery_announces_active_tab_and_panel() {
    use rune::accesskit::{Action, Role};

    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.edit(None);
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    for active in ["league-of-legends", "valorant"] {
        let tree = runtime.accessibility_tree();
        let panel = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TabPanel)
            .unwrap();
        let tabs = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TabList)
            .unwrap();
        assert_eq!(tabs.1.children().len(), assets::Gallery::ALL.len());
        let mut selected_count = 0;
        for tab_id in tabs.1.children() {
            let (_, tab) = tree.nodes.iter().find(|(id, _)| id == tab_id).unwrap();
            assert_eq!(tab.role(), Role::Tab);
            let selected = tab.author_id() == Some(active);
            assert_eq!(tab.is_selected(), Some(selected));
            assert_eq!(tab.toggled(), None);
            if selected {
                selected_count += 1;
                assert_eq!(tab.controls(), &[panel.0]);
                assert_eq!(panel.1.label(), tab.label());
            }
        }
        assert_eq!(selected_count, 1);
        if active == "league-of-legends" {
            assert!(runtime.accessibility_action("valorant", Action::Click, None));
            runtime.frame(0.01);
        }
    }
}

#[cfg(test)]
#[test]
fn artwork_keyboard_navigation_works_before_thumbnails_are_ready() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.set_config("UIStyle", json!("tft"));
    desktop.set_config("TextScale", json!(2.0));
    desktop.edit(None);
    let mut presets = assets::Gallery::Tft.presets();
    let first = presets.next();
    let last = presets.last();
    // No Assets setup: keyboard selection must not depend on a finished image decode.
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.update(|_, tx| tx.focus("teamfight-tactics", true));
    runtime.frame(0.01);
    assert_eq!(runtime.presented_focus_key(), Some("teamfight-tactics"));
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.02);
    runtime.update(|desktop, _| assert_eq!(desktop.editor.gallery, assets::Gallery::Tft));
    runtime.update(|_, tx| tx.focus("background-preview", true));
    runtime.frame(0.03);
    assert_eq!(runtime.presented_focus_key(), Some("background-preview"));
    for (key, focus) in [(Key::Enter, first), (Key::End, last), (Key::Enter, last)] {
        runtime.key(KeyEvent {
            key,
            mods: Default::default(),
        });
        runtime.frame(0.03);
        assert_eq!(runtime.presented_focus_key(), focus);
    }
    runtime.update(|desktop, _| {
        assert_eq!(
            Some(desktop.editor.profile.custom_background_image.as_str()),
            last
        );
    });
    for (target, expected, time) in [
        ("valorant", Some("valorant"), 0.04),
        ("background-preview", last, 0.06),
        ("default-image", Some("default-image"), 0.08),
    ] {
        runtime.update(|_, tx| tx.focus(target, true));
        runtime.frame(time);
        assert_eq!(runtime.presented_focus_key(), Some(target));
        runtime.key(KeyEvent::from(Key::Enter));
        runtime.frame(time + 0.01);
        assert_eq!(runtime.presented_focus_key(), expected);
    }
    runtime.update(|desktop, tx| {
        assert!(desktop.editor.profile.custom_background_image.is_empty());
        desktop.show_gallery(assets::Gallery::Valorant);
        desktop.editor.profile.custom_background_image = "preset/tft-unshipped.webp".into();
        tx.focus("background-preview", true);
    });
    runtime.frame(0.10);
    runtime.key(KeyEvent::from(Key::Enter));
    runtime.frame(0.11);
    assert_eq!(
        runtime.presented_focus_key(),
        assets::Gallery::Valorant.presets().next()
    );
    runtime.update(|desktop, _| {
        assert_eq!(desktop.editor.gallery, assets::Gallery::Valorant);
        assert_eq!(
            desktop.editor.profile.custom_background_image,
            "preset/tft-unshipped.webp"
        );
    });
}

#[cfg(test)]
#[test]
fn editor_keyboard_cancel_discards_artwork_and_save_persists_it() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    let original_count = desktop.profiles().len();
    let artwork = "preset/valorant-astra.webp";
    let mut runtime = rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    for (target, key, save, time) in [
        ("account-name", Key::Escape, false, 0.01),
        ("cancel", Key::Enter, false, 0.03),
        ("save-account", Key::Enter, true, 0.05),
    ] {
        runtime.update(|desktop, _| {
            desktop.edit(None);
            desktop.select_background(artwork);
        });
        runtime.frame(time);
        runtime.update(|_, tx| tx.focus(target, true));
        runtime.frame(time);
        assert_eq!(runtime.presented_focus_key(), Some(target));
        runtime.key(KeyEvent::from(key));
        runtime.frame(time + 0.01);
        assert_eq!(runtime.presented_focus_key(), Some("add-account"));
        runtime.update(|desktop, _| {
            assert!(
                desktop.page == Page::Accounts,
                "activation from {target} did not exit the editor"
            );
            if !save {
                assert_eq!(desktop.profiles().len(), original_count);
            } else {
                assert_eq!(desktop.profiles().len(), original_count + 1);
                assert_eq!(
                    desktop.profiles()[original_count].custom_background_image,
                    artwork
                );
            }
        });
    }
}

#[cfg(test)]
#[test]
fn window_deactivation_clears_artwork_audition_without_changing_selection() {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop.edit(None);
    desktop.select_background("preset/league-elementalist-lux.webp");
    let mut runtime = rune::Runtime::new(desktop, ui::view, (1280.0, 720.0), rune::Env::default());
    runtime.frame(0.0);
    runtime.window_focus(true);
    runtime.frame(0.0);
    let audition = "preset/league-star-guardian-jinx.webp";
    runtime.update(|_, tx| tx.focus(audition, true));
    runtime.frame(0.0);
    runtime.update(|desktop, _| {
        assert_eq!(desktop.editor.artwork_audition, Some(audition));
    });
    for focused in [false, true] {
        runtime.window_focus(focused);
        runtime.frame(0.0);
        runtime.update(|desktop, _| {
            assert!(desktop.editor.artwork_audition.is_none());
            assert_eq!(
                desktop.editor.profile.custom_background_image,
                "preset/league-elementalist-lux.webp"
            );
        });
    }
}

#[cfg(test)]
#[test]
fn recovered_profile_offers_play_until_this_app_launches_it() {
    let mut desktop = Desktop::open_mode(true);
    let profile = desktop.profiles()[0].clone();
    desktop.set_config(session::OWNER_KEY, json!(profile.profile_name));
    assert!(!desktop.owns_active_session(&profile));

    desktop.trusted_owner = Some(profile.profile_name.clone());
    assert!(desktop.owns_active_session(&profile));
    desktop.set_config(session::OWNER_KEY, json!(""));
    assert!(!desktop.owns_active_session(&profile));
}

#[cfg(test)]
#[test]
fn preview_blocks_external_actions() {
    let mut desktop = Desktop::open_mode(true);
    type PreviewAction = (&'static str, fn(&mut Desktop));
    let actions: [PreviewAction; 5] = [
        ("Riot log cleanup", Desktop::clean_logs),
        ("Vanguard change", |d| d.change_vanguard(true)),
        ("session switching", |d| d.start_or_stop(0)),
        ("backup export", |d| d.prepare_backup(PathBuf::new(), true)),
        ("backup import", |d| d.prepare_backup(PathBuf::new(), false)),
    ];
    // Leave the waker unset so a broken preview guard cannot kick off real work.
    for (name, action) in actions {
        desktop.status = Status::default();
        action(&mut desktop);
        assert!(
            desktop
                .status
                .text(desktop.localizer())
                .contains("disabled in preview"),
            "{name}"
        );
    }
    assert!(desktop.backup_prompt.is_none());
    desktop.set_config("CheckForUpdates", json!(true));
    desktop.waker = Some(Arc::new(|| {}));
    desktop.check_updates();
    assert!(desktop.update_check.is_none());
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
        if preview {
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
            s.check_updates();
        });
    })
    .run();
    Ok(())
}
