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
    preset_preview: Option<Image>,
    artwork_audition: Option<(Image, String)>,
    upload: Option<Upload>,
}

struct Upload {
    bytes: Vec<u8>,
    extension: String,
    source: PathBuf,
    preview: Image,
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
    wallpapers: HashMap<String, Image>,
    wallpaper_results: Option<mpsc::Receiver<(String, Image)>>,
    thumbnails: Vec<Image>,
    thumbnails_ready: bool,
    two_xko_artwork: Vec<assets::Artwork>,
    two_xko_results: Option<mpsc::Receiver<io::Result<Vec<assets::Artwork>>>>,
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
            thumbnails: Vec::new(),
            thumbnails_ready: false,
            two_xko_artwork: Vec::new(),
            two_xko_results: None,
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
        if self.page == Page::Editor {
            self.prepare_gallery();
        }
    }

    fn prepare_gallery(&mut self) {
        // Only decode if the gallery is used, and keep it warm until the window closes.
        if self.thumbnails.is_empty()
            && let Some(assets) = &self.assets
        {
            self.thumbnails = assets.thumbnails();
            self.thumbnails_ready = self.thumbnails.iter().all(Image::is_ready);
        }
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
            let image = old.remove(path).or_else(|| assets.preset_background(path));
            if let Some(image) = image {
                self.wallpapers.insert(path.clone(), image);
            } else if startup && !assets.headless {
                pending.push(path.clone());
            } else if let Some(image) = Assets::local_background(&assets.cache, store.root(), path)
                && (!assets.headless || image.wait().is_ok())
            {
                self.wallpapers.insert(path.clone(), image);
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
            self.audio.play(cue);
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
        }
        self.page = page;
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
        self.editor = Editor::new(existing, profile);
        self.prepare_gallery();
        self.page = Page::Editor;
    }

    fn select_background(&mut self, path: &str) {
        self.editor.artwork_audition = None;
        self.editor.profile.custom_background_image = path.into();
        self.editor.preset_preview = self
            .assets
            .as_ref()
            .and_then(|assets| assets.preset_background(path));
        self.editor.upload = None;
        self.play(Cue::Click);
    }

    fn load_2xko_artwork(&mut self) {
        self.two_xko_artwork.clear();
        self.two_xko_results = None;
        let Some(folder) = self
            .config("TwoXkoArtworkFolder")
            .as_str()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        else {
            return;
        };
        let (Some(assets), Some(waker)) = (&self.assets, self.waker.clone()) else {
            return;
        };
        let cache = assets.cache.clone();
        if assets.headless {
            match assets::folder_artwork(&cache, &folder) {
                Ok(artwork) => self.two_xko_artwork = artwork,
                Err(error) => self.error(error),
            }
        } else {
            let (send, receive) = mpsc::channel();
            self.two_xko_results = Some(receive);
            thread::spawn(move || {
                let _ = send.send(assets::folder_artwork(&cache, &folder));
                waker();
            });
        }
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
        self.editor.artwork_audition = None;
        self.editor.upload = Some(Upload {
            bytes,
            extension,
            source: path.to_owned(),
            preview,
        });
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
        if !self.thumbnails_ready
            && !self.thumbnails.is_empty()
            && self.thumbnails.iter().all(Image::is_ready)
        {
            self.thumbnails_ready = true;
            changed |= self.page == Page::Editor;
        }
        if let Some(result) =
            self.two_xko_results
                .as_ref()
                .and_then(|results| match results.try_recv() {
                    Ok(result) => Some(result),
                    Err(mpsc::TryRecvError::Disconnected) => Some(Ok(Vec::new())),
                    Err(mpsc::TryRecvError::Empty) => None,
                })
        {
            self.two_xko_results = None;
            match result {
                Ok(artwork) => self.two_xko_artwork = artwork,
                Err(error) => self.error(error),
            }
            changed = true;
        }
        if let Some(results) = &self.wallpaper_results {
            for (path, image) in results.try_iter() {
                self.wallpapers.insert(path, image);
                changed = true;
            }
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
        });
    }

    fn confirm_backup(&mut self) {
        let Some(prompt) = &self.backup_prompt else {
            return;
        };
        if matches!(prompt.action, BackupAction::Export)
            && (prompt.password.text.chars().count() < 8
                || prompt.password.text != prompt.confirmation.text)
        {
            self.error("Enter the same password in both fields. Use at least eight characters.");
            return;
        }
        if matches!(prompt.action, BackupAction::Restore) && prompt.password.text.is_empty() {
            self.error("Enter the backup password.");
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
            self.thumbnails_ready = false;
            self.two_xko_artwork.clear();
            self.two_xko_results = None;
            self.assets = None;
            self.audio = Audio::default();
            CloseResponse::Close
        } else {
            tx.quit();
            CloseResponse::Defer
        }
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
        let page = desktop.page;
        let handled = event.key == Key::Escape && desktop.dismiss();
        if desktop.page != page {
            tx.instant();
        }
        handled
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
