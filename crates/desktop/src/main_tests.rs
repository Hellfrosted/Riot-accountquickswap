use super::*;

#[cfg(test)]
fn quiet_preview() -> Desktop {
    let mut desktop = Desktop::open_mode(true);
    desktop.set_config("AppAudioEnabled", json!(false));
    desktop
}

#[cfg(test)]
fn preview_runtime(desktop: Desktop) -> rune::Runtime<Desktop> {
    rune::Runtime::new(desktop, ui::view, (960.0, 540.0), rune::Env::default())
}

#[cfg(test)]
fn keyboard_preview(desktop: Desktop, focus: Option<&str>) -> rune::Runtime<Desktop> {
    let mut runtime = preview_runtime(desktop);
    runtime.frame(0.0);
    runtime.window_focus(true);
    if let Some(key) = focus {
        runtime.update(|_, tx| tx.focus(key, true));
        runtime.frame(0.01);
    }
    runtime
}
#[cfg(test)]
fn show_settings(desktop: &mut Desktop, tab: ui::SettingsTab) {
    desktop.show(Page::Settings);
    desktop.settings_tab = tab;
}

#[cfg(test)]
fn settings_desktop(tab: ui::SettingsTab) -> Desktop {
    let mut desktop = quiet_preview();
    show_settings(&mut desktop, tab);
    desktop
}

#[cfg(test)]
fn editor_desktop() -> Desktop {
    let mut desktop = quiet_preview();
    desktop.setup(Arc::new(|| {}));
    desktop.edit(None);
    desktop
}

#[cfg(test)]
fn resolve_dialog(runtime: &mut rune::Runtime<Desktop>, choice: Option<PathBuf>, time: f64) {
    assert!(runtime.file_dialog().is_some());
    runtime.resolve_file_dialog(choice).unwrap();
    runtime.frame(time);
    assert!(runtime.file_dialog().is_none());
}

#[cfg(test)]
fn freeze_config_mtime(desktop: &Desktop) -> PathBuf {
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
    path
}

#[cfg(test)]
fn config_mtime(path: &Path) -> std::time::SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

#[cfg(test)]
fn press(runtime: &mut rune::Runtime<Desktop>, key: Key, time: f64) {
    runtime.key(KeyEvent::from(key));
    runtime.frame(time);
}

#[cfg(test)]
fn press_enter(runtime: &mut rune::Runtime<Desktop>, focus: &str, time: f64) {
    assert_eq!(runtime.presented_focus_key(), Some(focus));
    press(runtime, Key::Enter, time);
}

#[cfg(test)]
fn press_key(runtime: &mut rune::Runtime<Desktop>, key: Key, time: f64, focus: &str) {
    assert_eq!(runtime.presented_focus_key(), Some(focus));
    press(runtime, key, time);
}

#[cfg(test)]
fn tap_to(runtime: &mut rune::Runtime<Desktop>, key: Key, time: f64, focus: &str) {
    press(runtime, key, time);
    assert_eq!(runtime.presented_focus_key(), Some(focus));
}

#[cfg(test)]
fn focus_key(runtime: &mut rune::Runtime<Desktop>, target: &str, time: f64) {
    runtime.update(|_, tx| tx.focus(target, true));
    runtime.frame(time);
    assert_eq!(runtime.presented_focus_key(), Some(target));
}

#[cfg(test)]
fn assert_radio_group(
    runtime: &rune::Runtime<Desktop>,
    label: &str,
    selected: &str,
    expected: &[&str],
) {
    use rune::accesskit::{Role, Toggled};
    let tree = runtime.accessibility_tree();
    let (_, group) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::RadioGroup && node.label() == Some(label))
        .unwrap_or_else(|| panic!("{label} radio group"));
    assert_eq!(
        group.children().len(),
        expected.len(),
        "{label} option count"
    );
    for (id, expected_id) in group.children().iter().zip(expected) {
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(node_id, _)| node_id == id)
            .unwrap();
        assert_eq!(node.role(), Role::RadioButton, "{label}/{expected_id} role");
        assert_eq!(node.author_id(), Some(*expected_id), "{label} option order");
        assert_eq!(
            node.toggled(),
            Some(if *expected_id == selected {
                Toggled::True
            } else {
                Toggled::False
            }),
            "{label}/{expected_id} toggled"
        );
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
    let mut desktop = editor_desktop();
    desktop.wallpapers.clear();
    let cache = &desktop.assets.as_ref().unwrap().cache;
    let damaged = cache.load(b"not an image".as_slice());
    assert!(damaged.wait().is_err());
    let valid =
        cache.load(assets::asset!("backgrounds/profiles_bg/044-valorant-astra.webp").as_slice());
    assert!(valid.wait().is_ok());

    let mut runtime = preview_runtime(desktop);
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
        }
        let final_path = "backgrounds/final.webp";
        send.send((final_path.to_owned(), valid.clone())).unwrap();
        drop(send);
        assert!(desktop.poll(0.0, tx));
        assert!(desktop.ready_wallpaper(final_path).is_some());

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

            assert_eq!(desktop.ready_thumbnail(path).is_some(), drawable);
            assert!(!desktop.poll(0.0, tx), "completion must not refresh twice");
        }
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

    let mut desktop = quiet_preview();
    desktop.setup(Arc::new(|| {}));
    let mut runtime = keyboard_preview(desktop, None);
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
    press(&mut runtime, Key::End, 0.06);
    runtime.frame(0.07);
    assert_eq!(runtime.presented_focus_key(), Some(last_artwork));
    runtime.update(|desktop, _| {
        assert!(desktop.thumbnails.contains_key(last_artwork));
    });
}

#[cfg(test)]
#[test]
fn hiding_the_editor_releases_preset_artwork_until_reopened() {
    let mut desktop = editor_desktop();
    desktop.set_config("CloseToTray", json!(true));
    desktop.tray_available = true;
    let path = "preset/valorant-astra.webp";
    assert!(desktop.select_background(path));
    assert!(desktop.editor.preset_preview.is_some());
    desktop.editor.artwork_audition = Some("preset/valorant-breach.webp");
    let mut runtime = preview_runtime(desktop);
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
    let mut desktop = editor_desktop();
    desktop.set_config("CloseToTray", json!(true));
    desktop.tray_available = true;
    let preset = "preset/valorant-breach.webp";
    assert!(desktop.select_background(preset));
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/backgrounds/profiles_bg/044-valorant-astra.webp");
    desktop.upload_background(&source).unwrap();
    let original_bytes = fs::read(source).unwrap();

    let mut runtime = preview_runtime(desktop);
    runtime.update(|desktop, tx| {
        assert!(matches!(desktop.close(tx), CloseResponse::Close));
        desktop.restore_view_assets();
        assert!(desktop.page == Page::Editor);
        assert_eq!(desktop.editor.profile.custom_background_image, preset);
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
fn built_in_artwork_survives_tab_changes_and_reopens_in_its_gallery() {
    use assets::Gallery;

    let mut desktop = editor_desktop();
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
fn shell_navigation_responds_to_enter_in_the_rail() {
    for style in [
        "league_client",
        "valorant",
        "tft",
        "2xko",
        "material",
        "fluent",
        "tokyo_night",
        "jetstream",
        "doki",
    ] {
        let mut desktop = quiet_preview();
        desktop.set_config("UIStyle", json!(style));
        let mut runtime = keyboard_preview(desktop, None);
        for (key, page, time) in [
            ("settings", Page::Settings, 0.01),
            ("add-account", Page::Editor, 0.03),
            ("accounts", Page::Accounts, 0.05),
        ] {
            focus_key(&mut runtime, key, time);
            press_enter(&mut runtime, key, time + 0.01);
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
    let desktop = quiet_preview();
    let directory = desktop.profiles()[0].directory_name.clone();
    let profile_count = desktop.profiles().len();
    let manage = format!("manage-{directory}");
    let artwork = assets::Gallery::Valorant.presets().next().unwrap();
    let mut runtime = keyboard_preview(desktop, None);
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
            for key in [Key::Enter, Key::Home, Key::Down, Key::Up] {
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
    let mut desktop = settings_desktop(ui::SettingsTab::Appearance);
    desktop.set_config("TextScale", json!(1.25));
    let path = freeze_config_mtime(&desktop);
    let before = config_mtime(&path);
    let mut runtime = keyboard_preview(desktop, Some("TextScale"));
    for (id, scale, time) in [("125", 1.25, 0.02), ("150", 1.5, 0.04)] {
        press_enter(&mut runtime, "TextScale", time);
        runtime.resolve_popup(Some(id)).unwrap();
        runtime.frame(time + 0.01);
        runtime.update(|desktop, _| assert_eq!(desktop.config("TextScale"), json!(scale)));
        assert_eq!(
            config_mtime(&path) == before,
            id == "125",
            "persistence for {id}%"
        );
    }
}

#[cfg(test)]
#[test]
fn settings_color_mode_menu_opens_with_enter_without_changing_selection() {
    let mut desktop = settings_desktop(ui::SettingsTab::Appearance);
    desktop.set_config("UIStyle", json!("tft"));
    desktop.set_config("ThemeMode", json!("dark"));
    let path = freeze_config_mtime(&desktop);
    let original = config_mtime(&path);
    let mut runtime = keyboard_preview(desktop, Some("ThemeMode"));
    press_enter(&mut runtime, "ThemeMode", 0.02);
    assert!(
        runtime.popup_menu().is_some(),
        "Enter did not open the picker"
    );
    runtime.resolve_popup(None).unwrap();
    runtime.update(|desktop, _| assert_eq!(desktop.config("ThemeMode"), json!("dark")));
    runtime.frame(0.03);
    press_enter(&mut runtime, "ThemeMode", 0.04);
    runtime.resolve_popup(Some("dark")).unwrap();
    runtime.frame(0.05);
    assert_eq!(
        config_mtime(&path),
        original,
        "already-saved color mode was written"
    );
    press_enter(&mut runtime, "ThemeMode", 0.06);
    runtime.resolve_popup(Some("light")).unwrap();
    runtime.update(|desktop, _| assert_eq!(desktop.config("ThemeMode"), json!("light")));
    assert_ne!(
        config_mtime(&path),
        original,
        "new color mode was not written"
    );
}

#[cfg(test)]
#[test]
fn settings_tokyo_color_mode_picks_night_storm_and_light() {
    let mut desktop = settings_desktop(ui::SettingsTab::Appearance);
    desktop.set_config("UIStyle", json!("tokyo_night"));
    desktop.set_config("ThemeMode", json!("night"));
    let mut runtime = keyboard_preview(desktop, Some("ThemeMode"));
    for (id, time) in [("storm", 0.02), ("light", 0.04), ("night", 0.06)] {
        press_enter(&mut runtime, "ThemeMode", time);
        assert!(
            runtime.popup_menu().is_some(),
            "Enter did not open the Tokyo Night color mode picker"
        );
        runtime.resolve_popup(Some(id)).unwrap();
        runtime.update(|desktop, _| {
            assert_eq!(desktop.config("ThemeMode"), json!(id));
            assert_eq!(desktop.config("UIStyle"), json!("tokyo_night"));
        });
        runtime.frame(time + 0.01);
    }
}

#[cfg(test)]
#[test]
fn editor_themes_without_a_color_mode_choice_report_none() {
    // Editor palettes are fixed (Tokyo Night excepted): there is no mode to
    // pick, so the row reads None and exposes no ThemeMode control at all.
    for style in ["material", "fluent", "jetstream", "doki"] {
        let mut desktop = settings_desktop(ui::SettingsTab::Appearance);
        desktop.set_config("UIStyle", json!(style));
        let mut runtime = keyboard_preview(desktop, None);
        runtime.frame(0.02);
        let tree = runtime.accessibility_tree();
        let texts: Vec<&str> = tree
            .nodes
            .iter()
            .flat_map(|(_, node)| [node.label(), node.value(), node.description()])
            .flatten()
            .collect();
        assert!(
            texts.contains(&"None"),
            "{style} color mode does not read None"
        );
        assert!(
            !texts.contains(&"Dark"),
            "{style} color mode still reads Dark"
        );
        assert!(
            !tree
                .nodes
                .iter()
                .any(|(_, node)| node.author_id() == Some("ThemeMode")),
            "{style} exposes a ThemeMode picker"
        );
    }
}

#[cfg(test)]
#[test]
fn editor_announces_the_inherited_launch_channel_without_overriding_it() {
    use rune::accesskit::{Role, Toggled};

    for default_pbe in [false, true] {
        let mut desktop = quiet_preview();
        desktop.set_config("UsePbe", json!(default_pbe));
        desktop.edit(Some(0));
        desktop.editor.profile.use_pbe = None;
        let mut runtime = preview_runtime(desktop);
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
        press_enter(&mut runtime, key, 0.02);
        runtime.update(|desktop, _| assert_eq!(desktop.editor.profile.use_pbe, Some(default_pbe)));
        runtime.frame(0.03);
        tap_to(&mut runtime, Key::Enter, 0.04, key);
        runtime.update(|desktop, _| assert_eq!(desktop.editor.profile.use_pbe, Some(default_pbe)));
    }
}

#[cfg(test)]
#[test]
fn reselecting_a_shared_settings_source_does_not_rewrite_settings() {
    use crate::preferences::RIOT_SOURCE;

    let mut desktop = settings_desktop(ui::SettingsTab::Sync);
    let source = desktop.profiles()[0].directory_name.clone();
    desktop.set_config(RIOT_SOURCE, json!(source));
    let path = freeze_config_mtime(&desktop);
    let before = config_mtime(&path);
    let mut runtime = keyboard_preview(desktop, Some(RIOT_SOURCE));
    let selected = format!("profile:{source}");
    for (id, expected, time) in [
        (selected.as_str(), source.as_str(), 0.02),
        ("none", "", 0.04),
    ] {
        press_enter(&mut runtime, RIOT_SOURCE, time);
        runtime.resolve_popup(Some(id)).unwrap();
        runtime.frame(time + 0.01);
        runtime
            .update(|desktop, _| assert_eq!(desktop.config(RIOT_SOURCE).as_str(), Some(expected)));
        assert_eq!(config_mtime(&path) == before, id == selected);
    }
}

#[cfg(test)]
#[test]
fn league_source_picker_can_replace_and_clear_a_legacy_name() {
    use crate::preferences::{LEAGUE_SOURCE, source_profile};

    let mut desktop = quiet_preview();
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

    show_settings(&mut desktop, ui::SettingsTab::Sync);
    let mut runtime = keyboard_preview(desktop, Some(LEAGUE_SOURCE));
    let selected = format!("profile:{directory}");
    for (id, expected, time) in [
        (selected.as_str(), directory.as_str(), 0.02),
        ("none", "", 0.04),
    ] {
        press_enter(&mut runtime, LEAGUE_SOURCE, time);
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
    let desktop = settings_desktop(ui::SettingsTab::Data);
    let mut runtime = keyboard_preview(desktop, Some("export-backup"));
    for (target, key, time) in [
        ("password", Key::Escape, 0.02),
        ("cancel", Key::Enter, 0.05),
    ] {
        runtime.update(|desktop, _| {
            desktop.backup_prompt = Some(BackupPrompt::new(BackupAction::Export, PathBuf::new()));
        });
        runtime.frame(time);
        focus_key(&mut runtime, target, time + 0.01);
        press_key(&mut runtime, key, time + 0.02, target);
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
        let mut desktop = settings_desktop(ui::SettingsTab::Data);
        desktop.set_config("SelectedLanguage", json!("es_ES"));
        desktop.status = Status::Raw("Previous account status".into());
        desktop.backup_prompt = Some(BackupPrompt::new(action, PathBuf::new()));
        let mut runtime = keyboard_preview(desktop, Some(button));
        press_enter(&mut runtime, button, 0.02);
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
            "Escribe la misma contraseña en ambos campos. Usa al menos doce caracteres."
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
        press_key(&mut runtime, Key::Escape, 0.03, button);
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

    let desktop = settings_desktop(ui::SettingsTab::Data);
    let mut runtime = keyboard_preview(desktop, None);
    for (key, expected, time) in [
        ("export-backup", FileDialogKind::Save, 0.01),
        ("import-backup", FileDialogKind::Open, 0.04),
    ] {
        focus_key(&mut runtime, key, time);
        press_enter(&mut runtime, key, time + 0.01);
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
    let mut desktop = quiet_preview();
    desktop.page = Page::Settings;
    let original = desktop.config("RiotClientLocation");
    let mut runtime = keyboard_preview(desktop, Some("select-riot-client"));
    press_enter(&mut runtime, "select-riot-client", 0.02);
    resolve_dialog(&mut runtime, None, 0.03);
    assert_eq!(runtime.presented_focus_key(), Some("select-riot-client"));
    runtime.update(|desktop, _| assert_eq!(desktop.config("RiotClientLocation"), original));
}

#[cfg(test)]
#[test]
fn keyboard_channel_choices_keep_profile_and_settings_independent() {
    let mut desktop = quiet_preview();
    desktop.set_config("UsePbe", json!(false));
    let path = freeze_config_mtime(&desktop);
    let before = config_mtime(&path);
    desktop.page = Page::Settings;
    let mut runtime = keyboard_preview(desktop, Some("live"));
    press_enter(&mut runtime, "live", 0.015);
    assert_eq!(runtime.presented_focus_key(), Some("live"));
    assert_eq!(
        config_mtime(&path),
        before,
        "reselecting Live rewrote Settings"
    );
    tap_to(&mut runtime, Key::Right, 0.02, "pbe");
    assert_ne!(
        config_mtime(&path),
        before,
        "selecting PBE did not write Settings"
    );
    assert_radio_group(
        &runtime,
        "Channel for older accounts",
        "pbe",
        &["live", "pbe"],
    );
    runtime.update(|desktop, _| {
        assert_eq!(desktop.config("UsePbe"), json!(true));
        desktop.edit(None);
        assert_eq!(desktop.editor.profile.use_pbe, Some(false));
    });
    runtime.frame(0.03);
    focus_key(&mut runtime, "pbe", 0.04);
    press_enter(&mut runtime, "pbe", 0.05);
    runtime.update(|desktop, _| {
        assert_eq!(desktop.editor.profile.use_pbe, Some(true));
        assert_eq!(desktop.config("UsePbe"), json!(true));
    });
    tap_to(&mut runtime, Key::Left, 0.06, "live");
    runtime.update(|desktop, _| {
        assert_eq!(desktop.editor.profile.use_pbe, Some(false));
        assert_eq!(desktop.config("UsePbe"), json!(true));
    });
    assert_radio_group(&runtime, "Launch channel", "live", &["live", "pbe"]);
}

#[cfg(test)]
#[test]
fn settings_switch_toggles_with_enter_and_keeps_focus() {
    let mut desktop = quiet_preview();
    desktop.set_config("CloseToTray", json!(false));
    desktop.page = Page::Settings;
    let mut runtime = keyboard_preview(desktop, Some("CloseToTray"));
    for (enabled, time) in [(true, 0.02), (false, 0.03)] {
        press_enter(&mut runtime, "CloseToTray", time);
        runtime.update(|desktop, _| assert_eq!(desktop.config("CloseToTray"), json!(enabled)));
    }
    assert_eq!(runtime.presented_focus_key(), Some("CloseToTray"));
}

#[cfg(test)]
#[test]
fn settings_keyboard_can_select_an_editor_theme_without_layout_drift() {
    let mut desktop = settings_desktop(ui::SettingsTab::Appearance);
    desktop.set_config("UIStyle", json!("league_client"));
    let mut runtime = keyboard_preview(desktop, None);
    let key_bounds = |runtime: &rune::Runtime<Desktop>| {
        runtime
            .accessibility_tree()
            .nodes
            .iter()
            .filter_map(|(_, node)| node.author_id().map(|id| (id.to_owned(), node.bounds())))
            .collect::<std::collections::HashMap<_, _>>()
    };
    let before = key_bounds(&runtime);
    focus_key(&mut runtime, "tokyo_night", 0.01);
    press_enter(&mut runtime, "tokyo_night", 0.02);
    assert_eq!(runtime.presented_focus_key(), Some("tokyo_night"));
    runtime.update(|desktop, _| {
        assert_eq!(desktop.config("UIStyle"), json!("tokyo_night"));
    });
    runtime.frame(0.03);
    let immediate = key_bounds(&runtime);
    runtime.frame(1.0);
    let settled = key_bounds(&runtime);
    for key in ["settings", "settings-appearance", "tokyo_night"] {
        assert_eq!(immediate[key], settled[key], "{key} still moving");
        assert_eq!(before[key], settled[key], "{key} moved across themes");
    }
    tap_to(&mut runtime, Key::Right, 1.01, "jetstream");
    runtime.update(|desktop, _| {
        assert_eq!(desktop.config("UIStyle"), json!("jetstream"));
    });
    assert_radio_group(
        &runtime,
        "Theme",
        "jetstream",
        &[
            "league_client",
            "valorant",
            "tft",
            "2xko",
            "material",
            "fluent",
            "tokyo_night",
            "jetstream",
            "doki",
        ],
    );
}

#[cfg(test)]
#[test]
fn settings_keyboard_activation_keeps_focus_when_theme_changes() {
    let mut desktop = quiet_preview();
    desktop.set_config("UIStyle", json!("league_client"));
    desktop.page = Page::Settings;
    let mut runtime = keyboard_preview(desktop, None);
    for (key, time) in [("settings-appearance", 0.01), ("tft", 0.03)] {
        focus_key(&mut runtime, key, time);
        press_enter(&mut runtime, key, time + 0.01);
        assert_eq!(runtime.presented_focus_key(), Some(key));
    }
    runtime.update(|desktop, _| assert_eq!(desktop.config("UIStyle"), json!("tft")));
    tap_to(&mut runtime, Key::Right, 0.05, "2xko");
    runtime.update(|desktop, _| assert_eq!(desktop.config("UIStyle"), json!("2xko")));
    tap_to(&mut runtime, Key::Tab, 0.06, "ThemeMode");
    let mut back = KeyEvent::from(Key::Tab);
    back.mods.shift = true;
    runtime.key(back);
    runtime.frame(0.07);
    assert_eq!(runtime.presented_focus_key(), Some("2xko"));
}

#[cfg(test)]
#[test]
fn a_corrupt_replacement_keeps_the_pending_upload_and_allows_retry() {
    let mut desktop = editor_desktop();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/backgrounds/profiles_bg/044-valorant-astra.webp");
    desktop.upload_background(&source).unwrap();
    let original = desktop.editor.upload.as_ref().unwrap();
    let image_id = original.preview.id();
    let original_bytes = fs::read(&source).unwrap();
    let fixture = tempfile::tempdir().unwrap();
    let corrupt = fixture.path().join("broken.webp");
    fs::write(&corrupt, b"not a WebP").unwrap();

    let mut runtime = keyboard_preview(desktop, Some("upload-background"));
    press(&mut runtime, Key::Enter, 0.02);
    resolve_dialog(&mut runtime, Some(corrupt), 0.03);
    assert_eq!(runtime.presented_focus_key(), Some("upload-background"));
    runtime.update(|desktop, _| {
        assert!(matches!(&desktop.status, Status::Raw(message) if !message.is_empty()));
        let upload = desktop.editor.upload.as_ref().unwrap();
        assert_eq!(upload.preview.id(), image_id);
        assert_eq!(upload.bytes, original_bytes);
    });

    let replacement = source.with_file_name("045-valorant-breach.webp");
    let replacement_bytes = fs::read(&replacement).unwrap();
    press(&mut runtime, Key::Enter, 0.04);
    resolve_dialog(&mut runtime, Some(replacement), 0.05);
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

    let mut desktop = editor_desktop();
    let preset = Gallery::League.presets().next().unwrap();
    desktop.select_background(preset);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets/backgrounds/profiles_bg/044-valorant-astra.webp");
    let mut runtime = keyboard_preview(desktop, Some("upload-background"));
    for (time, choice) in [(0.02, None), (0.04, Some(fixture))] {
        press_enter(&mut runtime, "upload-background", time);
        let picked = choice.is_some();
        resolve_dialog(&mut runtime, choice, time + 0.01);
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
    press_enter(&mut runtime, "background-preview", 0.07);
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
    press_enter(&mut runtime, preset, 0.09);
    runtime.update(|desktop, _| {
        assert!(desktop.editor.upload.is_none());
        assert!(desktop.editor.preset_preview.is_some());
        assert_eq!(desktop.editor.profile.custom_background_image, preset);
    });
}

#[cfg(test)]
#[test]
fn artwork_arrows_follow_rows_including_a_partial_last_row() {
    for (scale, columns) in [(1.0, 4), (2.0, 2)] {
        let mut desktop = quiet_preview();
        desktop.set_config("TextScale", json!(scale));
        desktop.edit(None);
        let tiles: Vec<_> = desktop.editor.gallery.presets().collect();
        let last = tiles.len() - 1;
        let last_row = last - last % columns;
        assert!(last % columns < columns - 1);
        let mut runtime = keyboard_preview(desktop, Some(tiles[columns - 1]));
        assert_eq!(runtime.presented_focus_key(), Some(tiles[columns - 1]));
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
            tap_to(&mut runtime, key, time, tiles[expected]);
        }
    }
}

#[cfg(test)]
#[test]
fn card_artwork_preview_falls_back_when_a_saved_upload_cannot_decode() {
    let mut desktop = editor_desktop();
    let stored = "backgrounds/damaged.webp";
    desktop.select_background(stored);
    let cache = &desktop.assets.as_ref().unwrap().cache;
    let damaged = cache.load(b"not an image".as_slice());
    assert!(damaged.wait().is_err());
    let valid =
        cache.load(assets::asset!("backgrounds/profiles_bg/044-valorant-astra.webp").as_slice());
    assert!(valid.wait().is_ok());
    let mut runtime = preview_runtime(desktop);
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

    let mut desktop = quiet_preview();
    desktop.edit(None);
    let mut runtime = preview_runtime(desktop);
    let chosen = "preset/valorant-astra.webp";
    let audition = "preset/valorant-breach.webp";
    for (time, selection, focused, ready, caption) in [
        (0.0, "", None, false, "Default image"),
        (0.01, chosen, None, false, "Astra"),
        (0.02, chosen, Some(audition), false, "Astra"),
        (0.03, chosen, Some(audition), true, "Breach"),
        (0.04, chosen, None, false, "Astra"),
    ] {
        runtime.update(|desktop, _| {
            desktop.select_background(selection);
            if let Some(path) = focused {
                desktop.editor.artwork_audition = Some(path);
            }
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
fn assert_active_tab(runtime: &rune::Runtime<Desktop>, active: &str, expected_tabs: usize) {
    use rune::accesskit::{Orientation, Role};
    let tree = runtime.accessibility_tree();
    let tabs = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::TabList)
        .expect("tab list");
    let panel = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::TabPanel)
        .expect("tab panel");
    assert_eq!(tabs.1.children().len(), expected_tabs, "tab count");
    assert_eq!(tabs.1.orientation(), Some(Orientation::Horizontal));
    let mut selected = Vec::new();
    for tab_id in tabs.1.children() {
        let (_, tab) = tree.nodes.iter().find(|(id, _)| id == tab_id).unwrap();
        assert_eq!(tab.role(), Role::Tab);
        assert_eq!(tab.toggled(), None);
        assert_eq!(tab.is_selected(), Some(tab.author_id() == Some(active)));
        if tab.author_id() == Some(active) {
            selected.push(tab.author_id().unwrap());
            assert_eq!(tab.controls(), &[panel.0]);
            assert_eq!(panel.1.label(), tab.label());
        }
    }
    assert_eq!(selected, [active], "selected tab");
}

#[cfg(test)]
#[test]
fn settings_announces_active_tab_and_panel_in_every_theme() {
    use rune::accesskit::Action;

    for style in ["league_client", "valorant", "tft", "2xko"] {
        let mut desktop = quiet_preview();
        desktop.set_config("UIStyle", json!(style));
        desktop.show(Page::Settings);
        let mut runtime = keyboard_preview(desktop, Some("settings-general"));
        tap_to(&mut runtime, Key::Down, 0.02, "settings-general");
        press_enter(&mut runtime, "settings-general", 0.025);
        for active in ["settings-general", "settings-appearance"] {
            assert_active_tab(&runtime, active, ui::SettingsTab::ALL.len());
            if active == "settings-general" {
                tap_to(&mut runtime, Key::Right, 0.03, "settings-appearance");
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
    use rune::accesskit::Action;

    let mut desktop = quiet_preview();
    desktop.edit(None);
    let mut runtime = preview_runtime(desktop);
    runtime.frame(0.0);
    for active in ["league-of-legends", "valorant"] {
        assert_active_tab(&runtime, active, assets::Gallery::ALL.len());
        if active == "league-of-legends" {
            assert!(runtime.accessibility_action("valorant", Action::Click, None));
            runtime.frame(0.01);
        }
    }
}

#[cfg(test)]
#[test]
fn artwork_keyboard_navigation_works_before_thumbnails_are_ready() {
    let mut desktop = quiet_preview();
    desktop.set_config("UIStyle", json!("tft"));
    desktop.set_config("TextScale", json!(2.0));
    desktop.edit(None);
    let mut presets = assets::Gallery::Tft.presets();
    let first = presets.next();
    let last = presets.last();
    let mut runtime = keyboard_preview(desktop, Some("teamfight-tactics"));
    press_enter(&mut runtime, "teamfight-tactics", 0.02);
    runtime.update(|desktop, _| assert_eq!(desktop.editor.gallery, assets::Gallery::Tft));
    focus_key(&mut runtime, "background-preview", 0.03);
    for (key, focus) in [(Key::Enter, first), (Key::End, last), (Key::Enter, last)] {
        runtime.key(KeyEvent {
            key,
            mods: rune::Mods::default(),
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
        focus_key(&mut runtime, target, time);
        press_enter(&mut runtime, target, time + 0.01);
        assert_eq!(runtime.presented_focus_key(), expected);
    }
    runtime.update(|desktop, tx| {
        assert_eq!(desktop.editor.profile.custom_background_image, "");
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
    let desktop = quiet_preview();
    let original_count = desktop.profiles().len();
    let artwork = "preset/valorant-astra.webp";
    let mut runtime = keyboard_preview(desktop, None);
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
        focus_key(&mut runtime, target, time);
        press_key(&mut runtime, key, time + 0.01, target);
        assert_eq!(runtime.presented_focus_key(), Some("add-account"));
        runtime.update(|desktop, _| {
            assert!(
                desktop.page == Page::Accounts,
                "activation from {target} did not exit the editor"
            );
            if save {
                assert_eq!(desktop.profiles().len(), original_count + 1);
                assert_eq!(
                    desktop.profiles()[original_count].custom_background_image,
                    artwork
                );
            } else {
                assert_eq!(desktop.profiles().len(), original_count);
            }
        });
    }
}

#[cfg(test)]
#[test]
fn window_deactivation_clears_artwork_audition_without_changing_selection() {
    let mut desktop = quiet_preview();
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
    type PreviewAction = (&'static str, fn(&mut Desktop));
    let mut desktop = Desktop::open_mode(true);
    let actions: [PreviewAction; 5] = [
        ("Riot log cleanup", Desktop::clean_logs),
        ("Vanguard change", |d| d.change_vanguard(true)),
        ("session switching", |d| d.start_or_stop(0)),
        ("backup export", |d| {
            d.prepare_backup(PathBuf::new(), BackupAction::Export);
        }),
        ("backup import", |d| {
            d.prepare_backup(PathBuf::new(), BackupAction::Restore);
        }),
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

#[test]
fn ui_errors_do_not_leak_absolute_paths() {
    assert_eq!(
        sanitize_for_display(
            r"Could not read C:\Users\alice\AppData\Local\Riot-accountquickswap\data\configs.json. (os error 5)"
        ),
        "Could not read configs.json. (os error 5)"
    );
    assert_eq!(
        sanitize_for_display(
            r"Recovery files remain in \\server\share\.riot-accountquickswap-session-AbC123"
        ),
        "Recovery files remain in .riot-accountquickswap-session-AbC123"
    );
    assert_eq!(sanitize_for_display("Plain failure."), "Plain failure.");
}
