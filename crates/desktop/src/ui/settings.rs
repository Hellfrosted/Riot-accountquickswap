use super::{Theme, action, button, choice, color, pick_backup, pick_client};
use crate::{Deletion, Desktop, audio::Cue, language};
use rune::{Color, El, HasPopup, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, row, text};
use serde_json::json;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    General,
    Appearance,
    Sync,
    Data,
}

impl SettingsTab {
    const ALL: [Self; 4] = [Self::General, Self::Appearance, Self::Sync, Self::Data];

    fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Sync => "sync",
            Self::Data => "data",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Sync => "Shared settings",
            Self::Data => "Account data",
        }
    }
}

pub(super) fn view(s: &Desktop, t: &Theme) -> El {
    let tab = s.settings_tab;
    let menu = col()
        .w(150.0 + (t.scale - 1.0) * 92.0)
        .gap(4.0)
        .child(
            text(t.tr("Settings"))
                .font(t.title(26.0))
                .color(t.foreground),
        )
        .child(el().h(6.0))
        .children(SettingsTab::ALL.into_iter().map(|item| {
            let active = item == tab;
            button(format!("settings-{}", item.key()), item.title(), t)
                .checked(active)
                .w_full()
                .h(32.0 + (t.scale - 1.0) * 16.0)
                .justify_start()
                .border(1.0, if active { t.accent } else { Color::TRANSPARENT })
                .fill(if active {
                    t.accent.alpha(0.12)
                } else {
                    Color::TRANSPARENT
                })
                .child(
                    t.label(
                        item.title(),
                        15.0,
                        if active { t.foreground } else { t.muted },
                    )
                    .wrap(),
                )
                .on_press_tx(move |s: &mut Desktop, tx| {
                    s.settings_tab = item;
                    s.play(Cue::Navigation);
                    tx.instant();
                })
        }));
    let options = match tab {
        SettingsTab::General => general(s, t),
        SettingsTab::Appearance => appearance(s, t),
        SettingsTab::Sync => sync(s, t),
        SettingsTab::Data => data(t),
    };
    row()
        .key("settings-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(18.0)
        .items_start()
        .child(menu)
        .child(
            col()
                .key(format!("settings-scroll-{}", tab.key()))
                .grow(1.0)
                .h_full()
                .min_h(0.0)
                .min_w(0.0)
                .max_w(840.0)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(14.0)
                .child(options),
        )
}

fn sections() -> El {
    col().w_full().gap(9.0)
}

fn section(title: &str, t: &Theme) -> El {
    col()
        .w_full()
        .padding(8.0)
        .gap(3.0)
        .fill(t.panel)
        .border(1.0, t.edge)
        .child(
            text(t.tr(title))
                .font(t.title(16.0))
                .color(t.accent)
                .padding(4.0)
                .wrap(),
        )
}

fn choices() -> El {
    row().gap(5.0).flex_wrap().justify_end()
}

fn setting_row(label: &str, controls: El, t: &Theme) -> El {
    row()
        .w_full()
        .padding(4.0)
        .gap(8.0)
        .items_center()
        .child(
            t.label(label, 14.0, t.foreground)
                .w(140.0 + (t.scale - 1.0) * 50.0)
                .wrap(),
        )
        .child(controls.grow(1.0).min_w(0.0))
}

fn option(title: &str, selected: bool, t: &Theme, set: impl Fn(&mut Desktop) + 'static) -> El {
    choice(title, selected, t, set).h(30.0 + (t.scale - 1.0) * 18.0)
}

fn dropdown(
    key: &'static str,
    label: &str,
    value: &str,
    menu: PopupMenu,
    t: &Theme,
    select: impl Fn(&mut Desktop, &str, &mut Tx) + Clone + 'static,
) -> El {
    setting_row(
        label,
        choices().child(
            button(key, label, t)
                .label(format!("{}: {value}", t.tr(label)))
                .has_popup(HasPopup::Menu)
                .w(180.0 + (t.scale - 1.0) * 110.0)
                .h(30.0 + (t.scale - 1.0) * 18.0)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(
                            t.raw(value, 15.0, t.foreground)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(t.raw("▾", 15.0, t.accent)),
                )
                .on_press_tx(move |_: &mut Desktop, tx| {
                    let select = select.clone();
                    tx.popup_menu(menu.clone(), key, move |s, picked, tx| {
                        if let Some(id) = picked {
                            select(s, id, tx);
                        }
                    });
                }),
        ),
        t,
    )
}

fn config_picker(
    key: &'static str,
    label: &str,
    options: &[(&str, &str)],
    selected: &str,
    t: &Theme,
) -> El {
    let &(id, value) = options
        .iter()
        .find(|(id, _)| *id == selected)
        .unwrap_or(&options[0]);
    dropdown(
        key,
        label,
        t.tr(value),
        PopupMenu::picker(options.iter().map(|(id, title)| (*id, t.tr(title))), id),
        t,
        move |s, id, _| s.set_config(key, json!(id)),
    )
}

fn general(s: &Desktop, t: &Theme) -> El {
    let pbe = s.config("UsePbe").as_bool().unwrap_or(false);
    let location = s
        .config("RiotClientLocation")
        .as_str()
        .filter(|path| !path.is_empty());
    sections()
        .child(
            section("Riot Client", t)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .padding(4.0)
                        .items_center()
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(3.0)
                                .child(t.label("Riot Client location", 15.0, t.foreground).wrap())
                                .child(
                                    t.raw(
                                        location.unwrap_or(t.tr("No folder selected")),
                                        14.0,
                                        t.muted,
                                    )
                                    .wrap(),
                                ),
                        )
                        .child(
                            button("select-riot-client", "Browse folders", t)
                                .child(t.label("Browse folders", 15.0, t.foreground))
                                .on_press_tx(pick_client),
                        ),
                )
                .child(setting_row(
                    "Default channel",
                    choices().children([("LIVE", false), ("PBE", true)].map(|(title, value)| {
                        option(title, pbe == value, t, move |s| {
                            s.set_config("UsePbe", json!(value))
                        })
                    })),
                    t,
                ))
                .child(toggle(s, t, "Appear offline", "AppearOffline", false)),
        )
        .child(
            section("Launcher", t)
                .child(toggle(s, t, "App audio", "AppAudioEnabled", true))
                .child(toggle(s, t, "Close to tray", "CloseToTray", false))
                .child(toggle(s, t, "Check for updates", "CheckForUpdates", true)),
        )
}

fn appearance(s: &Desktop, t: &Theme) -> El {
    let style = super::ui_style(s);
    let accent = s.config("AccentColor").as_str().unwrap_or("white");
    let locale = s.config("SelectedLanguage").as_str().unwrap_or("en_US");
    let mut theme = section("Interface", t).child(config_picker(
        "UIStyle",
        "Theme",
        &[
            ("league_client", "League Client"),
            ("clean", "Clean"),
            ("fancy", "Fancy"),
        ],
        style,
        t,
    ));
    if !t.league {
        theme = theme.child(setting_row(
            "Accent color",
            choices().children(super::ACCENTS.map(|(key, tint)| {
                button(key, key, t)
                    .size(30.0, 30.0)
                    .checked(accent == key)
                    .fill(color(tint))
                    .border(2.0, if accent == key { t.foreground } else { t.edge })
                    .child(t.raw(if accent == key { "✓" } else { "" }, 16.0, Color::BLACK))
                    .on_press(move |s: &mut Desktop| s.set_config("AccentColor", json!(key)))
            })),
            t,
        ));
    }
    const SIZES: [u16; 6] = [100, 115, 125, 150, 175, 200];
    const WINDOWS: [(u16, u16); 8] = [
        (1280, 720),
        (1600, 900),
        (1920, 1080),
        (2560, 1080),
        (3440, 1440),
        (3840, 1600),
        (5120, 1440),
        (5120, 2160),
    ];
    let size = format!("{:.0}", t.scale * 100.0);
    let text_size = dropdown(
        "TextScale",
        "Text size",
        &format!("{size}%"),
        PopupMenu::picker(SIZES.map(|p| (p.to_string(), format!("{p}%"))), &size),
        t,
        |s, id, _| {
            if let Ok(percent) = id.parse::<u16>() {
                s.set_config("TextScale", json!(f64::from(percent) / 100.0));
            }
        },
    );
    let window_size = dropdown(
        "window-presets",
        "Window size",
        t.tr("Choose a preset"),
        PopupMenu::new().items(
            WINDOWS
                .into_iter()
                .enumerate()
                .map(|(index, (w, h))| PopupItem::new(index.to_string(), format!("{w} × {h}"))),
        ),
        t,
        |_, id, tx| {
            if let Some(&(w, h)) = id
                .parse::<usize>()
                .ok()
                .and_then(|index| WINDOWS.get(index))
            {
                tx.resize_window((f32::from(w), f32::from(h)));
            }
        },
    );
    sections()
        .child(theme)
        .child(
            section("Text and language", t)
                .child(config_picker(
                    "SelectedLanguage",
                    "Language",
                    &language::LANGUAGES,
                    locale,
                    t,
                ))
                .child(text_size),
        )
        .child(section("Window", t).child(window_size))
}

fn sync(s: &Desktop, t: &Theme) -> El {
    use crate::{
        game_settings::Target,
        preferences::{LEAGUE_SOURCE, RIOT_SOURCE},
    };

    let targets = [
        (
            "Riot Client language",
            "SyncRiotClientSettings",
            "Riot Client source",
            RIOT_SOURCE,
            "Client language only.",
        ),
        (
            "League of Legends settings",
            "SyncGameSettings",
            "League settings source",
            LEAGUE_SOURCE,
            "Hotkeys, gameplay, audio and display.",
        ),
        (
            "Standalone TFT settings",
            Target::Tft.key(),
            "TFT settings source",
            Target::Tft.source_key(),
            "Local audio mixer and display settings.",
        ),
        (
            "VALORANT settings",
            Target::ValorantHost.key(),
            "VALORANT settings source",
            Target::ValorantHost.source_key(),
            "Local audio quality and display only. Crosshairs and keybinds stay with the account.",
        ),
    ];
    let default_enabled = targets
        .iter()
        .any(|(_, key, ..)| s.config(key).as_bool().unwrap_or(false));
    sections()
        .child(section("Preferences", t).child(toggle(
            s,
            t,
            "Sync settings",
            "SyncSettingsEnabled",
            default_enabled,
        )))
        .children(targets.map(|(title, key, label, source_key, detail)| {
            section(title, t)
                .child(t.label(detail, 13.0, t.muted).padding(4.0).wrap())
                .child(toggle(s, t, "Share settings", key, false))
                .child(settings_source(s, t, label, source_key))
        }))
}

fn settings_source(s: &Desktop, t: &Theme, label: &'static str, key: &'static str) -> El {
    let selected = s
        .store
        .as_ref()
        .and_then(|store| crate::preferences::source_profile(store, key));
    if s.profiles().is_empty() {
        return setting_row(
            label,
            choices().child(t.label("No accounts", 14.0, t.muted)),
            t,
        );
    }
    // Rune rejects empty menu IDs; only the stored setting uses an empty string.
    const NO_SOURCE: &str = "none";
    const PROFILE_PREFIX: &str = "profile:";
    let selected_id = selected.map_or_else(
        || NO_SOURCE.to_owned(),
        |profile| format!("{PROFILE_PREFIX}{}", profile.directory_name),
    );
    dropdown(
        key,
        label,
        selected.map_or(t.tr("Choose an account"), |profile| profile.display_name()),
        PopupMenu::picker(
            std::iter::once((NO_SOURCE.to_owned(), t.tr("No source"))).chain(
                s.profiles().iter().map(|profile| {
                    (
                        format!("{PROFILE_PREFIX}{}", profile.directory_name),
                        profile.display_name(),
                    )
                }),
            ),
            &selected_id,
        ),
        t,
        move |s, id, _| {
            let directory = if id == NO_SOURCE {
                ""
            } else if let Some(directory) = id.strip_prefix(PROFILE_PREFIX) {
                directory
            } else {
                return;
            };
            s.set_config(key, json!(directory));
            s.play(Cue::Toggle);
        },
    )
}

fn data(t: &Theme) -> El {
    sections()
        .child(
            section("Accounts", t)
                .child(setting_row(
                    "Encrypted backups",
                    choices()
                        .child(
                            button("export-backup", "Export backup", t)
                                .child(t.label("Export backup", 15.0, t.foreground))
                                .on_press_tx(|s: &mut Desktop, tx| pick_backup(s, tx, true)),
                        )
                        .child(
                            button("import-backup", "Restore backup", t)
                                .child(t.label("Restore backup", 15.0, t.foreground))
                                .on_press_tx(|s: &mut Desktop, tx| pick_backup(s, tx, false)),
                        ),
                    t,
                ))
                .child(setting_row(
                    "Profiles and sessions",
                    choices().child(
                        action("Delete all profiles", t, |s| {
                            if s.operation.is_none() && !s.profiles().is_empty() {
                                s.delete_confirmation = Some(Deletion::All);
                            }
                        })
                        .border(1.0, t.danger),
                    ),
                    t,
                )),
        )
        .child(
            section("Maintenance", t)
                .child(setting_row(
                    "Log files",
                    choices().child(action("Clean logs", t, Desktop::clean_logs)),
                    t,
                ))
                .child(setting_row(
                    "Vanguard",
                    choices()
                        .child(action("Start Vanguard", t, |s| s.change_vanguard(true)))
                        .child(action("Stop Vanguard", t, |s| s.change_vanguard(false))),
                    t,
                )),
        )
}

fn toggle(s: &Desktop, t: &Theme, title: &str, key: &'static str, default: bool) -> El {
    let enabled = s.config(key).as_bool().unwrap_or(default);
    button(key, title, t)
        .role("switch")
        .checked(enabled)
        .h(32.0 + (t.scale - 1.0) * 20.0)
        .padding(4.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.edge.alpha(0.55))
        .w_full()
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_center()
                .child(
                    t.label(title, 15.0, t.foreground)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(t.label(if enabled { "On" } else { "Off" }, 13.0, t.muted))
                .child(
                    row()
                        .size(36.0, 18.0)
                        .padding(3.0)
                        .items_center()
                        .border(1.0, if enabled { t.accent } else { t.muted })
                        .fill(if enabled {
                            t.accent.alpha(0.22)
                        } else {
                            t.background
                        })
                        .children((!enabled).then(|| el().size(10.0, 10.0).fill(t.muted)))
                        .child(el().grow(1.0))
                        .children(enabled.then(|| el().size(10.0, 10.0).fill(t.accent))),
                ),
        )
        .on_press(move |s: &mut Desktop| {
            s.set_config(key, json!(!enabled));
            if key == "CheckForUpdates" && !enabled {
                s.check_updates();
            }
            s.play(Cue::Toggle);
        })
}
