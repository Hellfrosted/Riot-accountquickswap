use super::{
    Skin, Theme, action, button, color, heading, pick_backup, pick_client, primary_ink,
    radio_choice,
};
use crate::{BackupAction, Deletion, Desktop, audio::Cue, language};
use fluent_bundle::FluentArgs;
use rune::{Color, El, HasPopup, Key, PopupItem, PopupMenu, ScrollSpec, Tx, col, el, row};
use serde_json::json;
use std::borrow::Cow;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    General,
    Appearance,
    Sync,
    Data,
}

impl SettingsTab {
    pub const ALL: [Self; 4] = [Self::General, Self::Appearance, Self::Sync, Self::Data];

    // (tab, key, title message id) in declaration order.
    const ROWS: [(Self, &'static str, &'static str); 4] = [
        (Self::General, "general", "general"),
        (Self::Appearance, "appearance", "appearance"),
        (Self::Sync, "sync", "shared-settings"),
        (Self::Data, "data", "account-data"),
    ];

    const fn key(self) -> &'static str {
        Self::ROWS[self as usize].1
    }

    const fn title(self) -> &'static str {
        Self::ROWS[self as usize].2
    }
}

pub(super) fn view(s: &Desktop, t: &Theme) -> El {
    let tab = s.settings_tab;
    let menu = row().w_full().flex_wrap();
    let panel_key = format!("settings-scroll-{}", tab.key());
    let menu = menu
        .role("tablist")
        .label(t.tr("settings"))
        .orientation(rune::Orientation::Horizontal)
        .focus_group()
        .on_key_preview(move |_: &mut Desktop, event, tx| {
            // Rune's tab group accepts both axes regardless of its accessible orientation.
            let cross_axis = matches!(event.key, Key::Up | Key::Down);
            if cross_axis {
                tx.live_only();
            }
            cross_axis
        })
        .gap(6.0)
        .children(SettingsTab::ALL.into_iter().map(|item| {
            let active = item == tab;
            let ink = if active { t.accent } else { t.muted };
            let tab = button(format!("settings-{}", item.key()), item.title(), t)
                .press_on_return()
                .role("tab")
                .focus_selected(active)
                .h_fit()
                .min_h(36.0)
                .justify_start()
                .fill(t.accent.alpha(if active { 0.13 } else { 0.0 }))
                .border_sides([0.0, 0.0, 2.0, 0.0], ink)
                .child(
                    t.label(
                        item.title(),
                        15.0,
                        if active { t.foreground } else { t.muted },
                    )
                    .wrap(),
                )
                .on_press(move |s: &mut Desktop, tx: &mut Tx| {
                    if s.settings_tab == item {
                        tx.live_only();
                    } else {
                        s.settings_tab = item;
                        s.play(Cue::Navigation);
                        tx.instant();
                    }
                });
            if active {
                tab.controls(&panel_key)
            } else {
                tab
            }
        }));
    let options = match tab {
        SettingsTab::General => general(s, t),
        SettingsTab::Appearance => appearance(s, t),
        SettingsTab::Sync => sync(s, t),
        SettingsTab::Data => data(t),
    };
    let content = col()
        .key(panel_key)
        .role("tabpanel")
        .label(t.tr(tab.title()))
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .max_w(850.0)
        .scroll(ScrollSpec::default())
        .scroll_edge_fade(12.0)
        .child(options);
    let body = col().gap(13.0).child(menu).child(content.w_full());
    col()
        .key("settings-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(15.0)
        .child(heading("settings", t))
        .child(body.grow(1.0).min_h(0.0).min_w(0.0))
}

fn sections() -> El {
    col().w_full().gap(14.0)
}

fn section(title: &str, t: &Theme) -> El {
    t.panel(col().w_full().padding(12.0).gap(6.0))
        .child(t.title_text(t.tr(title), 18.0, t.foreground).wrap())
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
                .w((t.scale - 1.0).mul_add(50.0, 140.0))
                .wrap(),
        )
        .child(controls.grow(1.0).min_w(0.0))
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
                .press_on_return()
                .label(t.message(
                    "setting-value",
                    &FluentArgs::from_iter([("label", t.tr(label).as_ref()), ("value", value)]),
                ))
                .has_popup(HasPopup::Menu)
                .w((t.scale - 1.0).mul_add(110.0, 180.0))
                .h_fit()
                .min_h((t.scale - 1.0).mul_add(18.0, 30.0))
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(8.0)
                        .child(t.raw(value, 15.0, t.foreground).grow(1.0).min_w(0.0).wrap())
                        .child(t.raw("▾", 15.0, t.accent)),
                )
                .on_press(move |_: &mut Desktop, tx: &mut Tx| {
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
    let title = |value| {
        if key == "SelectedLanguage" {
            Cow::Borrowed(value)
        } else {
            t.tr(value)
        }
    };
    let Some(&(id, value)) = options
        .iter()
        .find(|(id, _)| *id == selected)
        .or_else(|| options.first())
    else {
        return el();
    };
    dropdown(
        key,
        label,
        &title(value),
        PopupMenu::picker(options.iter().map(|(id, value)| (*id, title(value))), id),
        t,
        move |s, id, tx| {
            if s.config(key).as_str() == Some(id) {
                return;
            }
            let before = super::color_scheme(s);
            s.set_config(key, json!(id));
            let after = super::color_scheme(s);
            if before != after {
                tx.set_color_scheme(after);
            }
            tx.settle();
        },
    )
}

fn general(s: &Desktop, t: &Theme) -> El {
    let pbe = s.config("UsePbe").as_bool().unwrap_or(false);
    let location_value = s.config("RiotClientLocation");
    let location = location_value.as_str().filter(|path| !path.is_empty());
    sections()
        .child(
            section("riot-client", t)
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
                                .child(t.label("riot-client-location", 15.0, t.foreground).wrap())
                                .child(
                                    t.raw(
                                        location.map_or_else(
                                            || t.tr("no-folder-selected"),
                                            Cow::Borrowed,
                                        ),
                                        14.0,
                                        t.muted,
                                    )
                                    .wrap(),
                                ),
                        )
                        .child(
                            button("select-riot-client", "browse-folders", t)
                                .press_on_return()
                                .child(t.label("browse-folders", 15.0, t.foreground))
                                .on_press(pick_client),
                        ),
                )
                .child(setting_row(
                    "channel-for-older-accounts",
                    choices()
                        .role("radiogroup")
                        .label(t.tr("channel-for-older-accounts"))
                        .focus_group()
                        .children([("live", false), ("pbe", true)].map(|(title, value)| {
                            radio_choice(title, pbe == value, t)
                                .h((t.scale - 1.0).mul_add(18.0, 30.0))
                                .on_press(move |s: &mut Desktop, tx: &mut Tx| {
                                    if s.config("UsePbe").as_bool() == Some(value) {
                                        tx.live_only();
                                    } else {
                                        s.set_config("UsePbe", json!(value));
                                    }
                                })
                        })),
                    t,
                ))
                .child(toggle(s, t, "appear-offline", "AppearOffline", false)),
        )
        .child(
            section("launcher", t)
                .child(toggle(s, t, "app-audio", "AppAudioEnabled", true))
                .child(toggle(s, t, "close-to-tray", "CloseToTray", false))
                .child(toggle(s, t, "check-for-updates", "CheckForUpdates", true)),
        )
}

// Miniature heading markers and toggle knobs for the theme preview mock,
// mirroring the shapes `heading()` and `toggle()` draw at full size.
fn mini_marker(sample: &Theme) -> El {
    match sample.skin {
        Skin::League | Skin::Tft => el()
            .size(8.0, 8.0)
            .border(1.0, sample.accent)
            .rotate(std::f32::consts::FRAC_PI_4),
        Skin::Valorant => el().size(2.0, 10.0).fill(sample.accent),
        Skin::TwoXko => el().size(12.0, 4.0).fill(sample.accent).rotate(-0.35),
        Skin::Material | Skin::TokyoNight => el().size(8.0, 8.0).radius(4.0).fill(sample.accent),
        Skin::FluentDesign => el().size(4.0, 11.0).radius(2.0).fill(sample.accent),
        Skin::JetStream => el().size(10.0, 5.0).fill(sample.accent).rotate(-0.35),
        Skin::Doki => el()
            .size(8.0, 8.0)
            .radius(2.0)
            .border(1.0, sample.accent)
            .rotate(std::f32::consts::FRAC_PI_4),
        Skin::Neutral => el()
            .size(7.0, 7.0)
            .fill(sample.accent)
            .rotate(std::f32::consts::FRAC_PI_4),
    }
}

fn mini_knob(sample: &Theme) -> El {
    let knob = match sample.skin {
        Skin::League => el().size(6.0, 6.0).rotate(std::f32::consts::FRAC_PI_4),
        Skin::Valorant => el().size(3.0, 8.0),
        Skin::TwoXko => el().size(9.0, 7.0).rotate(0.22),
        Skin::Doki => el()
            .size(6.0, 6.0)
            .radius(1.0)
            .rotate(std::f32::consts::FRAC_PI_4),
        Skin::JetStream => el().size(5.0, 8.0).rotate(-0.25),
        _ => el().size(7.0, 7.0).radius(4.0),
    };
    knob.fill(sample.accent)
}

fn preview_rail(sample: &Theme) -> El {
    col()
        .w(28.0)
        .h_full()
        .padding(4.0)
        .gap(3.0)
        .items_center()
        .fill(sample.rail)
        .border_sides([0.0, 1.0, 0.0, 0.0], sample.edge)
        .child(el().size(14.0, 11.0).center().child(mini_marker(sample)))
        .child(
            el().size(16.0, 3.0)
                .radius(2.0)
                .fill(sample.accent.alpha(0.85)),
        )
        .child(
            el().size(16.0, 3.0)
                .radius(2.0)
                .fill(sample.muted.alpha(0.55)),
        )
        .child(el().grow(1.0))
        .child(
            el().size(16.0, 8.0)
                .radius(sample.radius().min(5.0))
                .fill(sample.accent),
        )
}

fn preview_art_accent(sample: &Theme) -> El {
    match sample.skin {
        Skin::League => el()
            .pin(Some(0.0), Some(0.0), Some(0.0), None)
            .h(2.0)
            .gradient(sample.edge, sample.accent),
        Skin::Valorant => el()
            .pin(Some(30.0), Some(0.0), Some(30.0), None)
            .h(2.0)
            .fill(sample.accent),
        Skin::Tft => el()
            .pin(Some(0.0), Some(0.0), None, Some(0.0))
            .w(10.0)
            .gradient(sample.accent, sample.rail),
        Skin::TwoXko => el()
            .pin(None, None, Some(4.0), Some(2.0))
            .size(14.0, 4.0)
            .fill(sample.accent)
            .rotate(-0.25),
        Skin::Material => el()
            .pin(Some(6.0), Some(8.0), None, None)
            .size(16.0, 4.0)
            .radius(2.0)
            .fill(sample.accent),
        _ => el()
            .pin(Some(0.0), None, Some(0.0), Some(1.0))
            .h(2.0)
            .fill(sample.accent),
    }
}

fn preview_card(sample: &Theme, pill_fill: Color) -> El {
    let art_accent = preview_art_accent(sample);
    col()
        .w_full()
        .h(24.0)
        .clip_rounded(sample.radius())
        .fill(sample.panel)
        .border(1.0, sample.edge)
        .child(
            el().w_full()
                .h(14.0)
                .gradient(sample.rail, sample.panel)
                .child(
                    el().pin(Some(5.0), Some(3.0), None, None)
                        .size(30.0, 4.0)
                        .radius(2.0)
                        .fill(sample.foreground.alpha(0.92)),
                )
                .child(
                    el().pin(None, Some(4.0), Some(4.0), None)
                        .size(5.0, 5.0)
                        .radius(3.0)
                        .fill(sample.accent),
                )
                .child(art_accent),
        )
        .child(
            row()
                .w_full()
                .h(10.0)
                .items_center()
                .padding(1.0)
                .gap(3.0)
                .child(
                    el().size(26.0, 3.0)
                        .radius(2.0)
                        .fill(sample.muted.alpha(0.65)),
                )
                .child(el().grow(1.0))
                .child(
                    el().size(26.0, 8.0)
                        .radius(sample.radius().min(4.0))
                        .fill(pill_fill)
                        .center()
                        .child(
                            el().size(4.0, 4.0)
                                .fill(primary_ink(sample))
                                .rotate(std::f32::consts::FRAC_PI_4),
                        ),
                ),
        )
}

fn preview_main(sample: &Theme) -> El {
    let pill_fill = match sample.skin {
        Skin::FluentDesign => color("#115ea3"),
        _ => sample.accent,
    };
    let track_radius = match sample.skin {
        Skin::Tft | Skin::Material | Skin::FluentDesign | Skin::TokyoNight | Skin::Doki => 5.0,
        Skin::JetStream => 2.0,
        _ => 0.0,
    };
    col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .padding(4.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .h(11.0)
                .items_center()
                .gap(4.0)
                .child(el().size(12.0, 11.0).center().child(mini_marker(sample)))
                .child(
                    el().size(40.0, 5.0)
                        .radius(2.0)
                        .fill(sample.foreground.alpha(0.85)),
                )
                .child(el().grow(1.0))
                .child(
                    row()
                        .size(24.0, 10.0)
                        .padding(2.0)
                        .items_center()
                        .border(1.0, sample.accent)
                        .fill(sample.accent.alpha(0.22))
                        .radius(track_radius)
                        .child(el().grow(1.0))
                        .child(mini_knob(sample)),
                ),
        )
        .child(preview_card(sample, pill_fill))
        .child(
            row()
                .w_full()
                .h(7.0)
                .items_center()
                .gap(4.0)
                .child(
                    el().size(28.0, 3.0)
                        .radius(2.0)
                        .fill(sample.accent.alpha(0.75)),
                )
                .child(el().grow(1.0))
                .child(
                    el().size(14.0, 3.0)
                        .radius(2.0)
                        .fill(sample.muted.alpha(0.6)),
                ),
        )
}

// A miniature of the real shell in the sampled theme: rail, heading with
// toggle, profile card with Play pill, and a footer line. Fixed pixels on
// purpose — mock geometry must not grow with the user's text scale.
fn theme_preview(sample: &Theme) -> El {
    el().w_full()
        .h(56.0)
        .clip_rounded(sample.radius())
        .fill(sample.background)
        .border(1.0, sample.edge)
        .child(
            row()
                .w_full()
                .h_full()
                .child(preview_rail(sample))
                .child(preview_main(sample)),
        )
}

fn theme_card(s: &Desktop, t: &Theme, style: &str, id: &'static str, title: &'static str) -> El {
    let sample = Theme::for_style(s, id);
    let active = style == id;
    let preview = theme_preview(&sample);
    button(id, title, t)
        .role("radio")
        .focus_selected(active)
        .press_on_return()
        .h_fit()
        .w_full()
        .min_w(0.0)
        .border(
            if active { 2.0 } else { 1.0 },
            if active { t.accent } else { t.edge },
        )
        .child(
            col()
                .w_full()
                .gap(5.0)
                .child(preview)
                .child(sample.title_text(t.tr(title), 14.0, t.foreground).wrap()),
        )
        .on_press(move |s: &mut Desktop, tx: &mut Tx| {
            if super::ui_style(s) == id {
                tx.live_only();
                return;
            }
            let before = super::color_scheme(s);
            s.set_config("UIStyle", json!(id));
            let after = super::color_scheme(s);
            if before != after {
                tx.set_color_scheme(after);
            }
            // Recoloring must land in one frame: an animated commit springs
            // the layout and fades remounted pieces in/out.
            tx.settle();
            s.play(Cue::Navigation);
        })
}

fn color_mode_row(s: &Desktop, t: &Theme, style: &str) -> El {
    if style == "tokyo_night" {
        const MODES: [&str; 3] = ["night", "storm", "light"];
        let mode = super::tokyo_mode(s, style);
        dropdown(
            "ThemeMode",
            "color-mode",
            &t.tr(mode),
            PopupMenu::picker(MODES.map(|value| (value, t.tr(value).into_owned())), mode),
            t,
            move |s: &mut Desktop, id, tx| {
                if super::tokyo_mode(s, "tokyo_night") == id {
                    return;
                }
                let before = super::color_scheme(s);
                s.set_config("ThemeMode", json!(id));
                s.set_config("UIStyle", json!("tokyo_night"));
                let after = super::color_scheme(s);
                if before != after {
                    tx.set_color_scheme(after);
                }
                tx.settle();
            },
        )
    } else if super::editor_theme(style) {
        setting_row(
            "color-mode",
            choices().child(
                t.panel(
                    el().w((t.scale - 1.0).mul_add(110.0, 180.0))
                        .min_h((t.scale - 1.0).mul_add(18.0, 30.0))
                        .padding(8.0)
                        .child(t.raw(t.tr("none"), 15.0, t.foreground)),
                ),
            ),
            t,
        )
    } else {
        config_picker(
            "ThemeMode",
            "color-mode",
            &[("dark", "dark"), ("light", "light")],
            if t.light { "light" } else { "dark" },
            t,
        )
    }
}

fn appearance(s: &Desktop, t: &Theme) -> El {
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
    let style = super::ui_style(s);
    let locale = language::picker_locale(s.config("SelectedLanguage").as_str().unwrap_or("en_US"));
    let mut theme = section("interface", t)
        .child(t.label("theme", 14.0, t.muted))
        .child(
            col()
                .role("radiogroup")
                .label(t.tr("theme"))
                .focus_group()
                .w_full()
                .equal_columns(3)
                .gap(7.0)
                .children(
                    [
                        ("league_client", "league-client"),
                        ("valorant", "valorant"),
                        ("tft", "teamfight-tactics"),
                        ("2xko", "game-2xko"),
                        ("material", "material-theme"),
                        ("fluent", "fluent-design"),
                        ("tokyo_night", "tokyo-night"),
                        ("jetstream", "jetstream"),
                        ("doki", "doki-theme"),
                    ]
                    .map(|(id, title)| theme_card(s, t, style, id, title)),
                ),
        );
    let mode_row = color_mode_row(s, t, style);
    theme = theme.child(mode_row.min_h(t.scale.mul_add(18.75, 24.0)));
    let size = format!("{:.0}", t.scale * 100.0);
    let text_size = dropdown(
        "TextScale",
        "text-size",
        &format!("{size}%"),
        PopupMenu::picker(SIZES.map(|p| (p.to_string(), format!("{p}%"))), &size),
        t,
        |s, id, _| {
            if let Ok(percent) = id.parse::<u16>() {
                let scale = f64::from(percent) / 100.0;
                if s.config("TextScale").as_f64() != Some(scale) {
                    s.set_config("TextScale", json!(scale));
                }
            }
        },
    );
    let window_size = dropdown(
        "window-presets",
        "window-size",
        &t.tr("choose-a-preset"),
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
            section("text-and-language", t)
                .child(config_picker(
                    "SelectedLanguage",
                    "language",
                    &language::LANGUAGES,
                    locale,
                    t,
                ))
                .child(text_size),
        )
        .child(section("window", t).child(window_size))
}

fn sync(s: &Desktop, t: &Theme) -> El {
    use crate::{
        game_settings::Target,
        preferences::{LEAGUE_SOURCE, RIOT_SOURCE},
    };

    let targets = [
        (
            "riot-client-language",
            "SyncRiotClientSettings",
            "riot-client-source",
            RIOT_SOURCE,
            "sync-client-description",
        ),
        (
            "league-of-legends-settings",
            "SyncGameSettings",
            "league-settings-source",
            LEAGUE_SOURCE,
            "sync-league-description",
        ),
        (
            "standalone-tft-settings",
            Target::Tft.key(),
            "tft-settings-source",
            Target::Tft.source_key(),
            "sync-tft-description",
        ),
        (
            "valorant-settings",
            Target::ValorantHost.key(),
            "valorant-settings-source",
            Target::ValorantHost.source_key(),
            "sync-valorant-description",
        ),
    ];
    let default_enabled = targets
        .iter()
        .any(|(_, key, ..)| s.config(key).as_bool().unwrap_or(false));
    sections()
        .child(section("preferences", t).child(toggle(
            s,
            t,
            "sync-settings",
            "SyncSettingsEnabled",
            default_enabled,
        )))
        .children(targets.map(|(title, key, label, source_key, detail)| {
            section(title, t)
                .child(t.label(detail, 13.0, t.muted).padding(4.0).wrap())
                .child(toggle(s, t, "share-settings", key, false))
                .child(settings_source(s, t, label, source_key))
        }))
}

fn settings_source(s: &Desktop, t: &Theme, label: &'static str, key: &'static str) -> El {
    // Rune rejects empty menu IDs; only the stored setting uses an empty string.
    const NO_SOURCE: &str = "none";
    const PROFILE_PREFIX: &str = "profile:";
    // Read through the operation snapshot; the store moves into the worker during operations.
    let selected = s
        .config(key)
        .as_str()
        .and_then(|directory| {
            s.profiles()
                .iter()
                .find(|profile| profile.directory_name == directory)
        })
        .or_else(|| {
            s.store
                .as_ref()
                .and_then(|store| crate::preferences::source_profile(store, key))
        });
    if s.profiles().is_empty() {
        return setting_row(
            label,
            choices().child(t.label("no-accounts", 14.0, t.muted)),
            t,
        );
    }
    let selected_id = selected.map_or_else(
        || NO_SOURCE.to_owned(),
        |profile| format!("{PROFILE_PREFIX}{}", profile.directory_name),
    );
    dropdown(
        key,
        label,
        &selected.map_or_else(
            || t.tr("choose-an-account"),
            |profile| Cow::Borrowed(profile.display_name()),
        ),
        PopupMenu::picker(
            std::iter::once((NO_SOURCE.to_owned(), t.tr("no-source").into_owned())).chain(
                s.profiles().iter().map(|profile| {
                    (
                        format!("{PROFILE_PREFIX}{}", profile.directory_name),
                        profile.display_name().to_owned(),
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
            if s.config(key).as_str() != Some(directory) {
                s.set_config(key, json!(directory));
                s.play(Cue::Toggle);
            }
        },
    )
}

fn data(t: &Theme) -> El {
    sections()
        .child(
            section("accounts", t)
                .child(setting_row(
                    "encrypted-backups",
                    choices()
                        .child(
                            button("export-backup", "export-backup", t)
                                .press_on_return()
                                .child(t.label("export-backup", 15.0, t.foreground))
                                .on_press(|s: &mut Desktop, tx: &mut Tx| {
                                    pick_backup(s, tx, BackupAction::Export);
                                }),
                        )
                        .child(
                            button("import-backup", "restore-backup", t)
                                .press_on_return()
                                .child(t.label("restore-backup", 15.0, t.foreground))
                                .on_press(|s: &mut Desktop, tx: &mut Tx| {
                                    pick_backup(s, tx, BackupAction::Restore);
                                }),
                        ),
                    t,
                ))
                .child(setting_row(
                    "profiles-and-sessions",
                    choices().child(
                        action("delete-all-profiles", t, |s| {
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
            section("maintenance", t)
                .child(setting_row(
                    "log-files",
                    choices().child(action("clean-logs", t, Desktop::clean_logs)),
                    t,
                ))
                .child(setting_row(
                    "vanguard",
                    choices()
                        .child(action("start-vanguard", t, |s| s.change_vanguard(true)))
                        .child(action("stop-vanguard", t, |s| s.change_vanguard(false))),
                    t,
                )),
        )
}

fn toggle(s: &Desktop, t: &Theme, title: &str, key: &'static str, default: bool) -> El {
    let enabled = s.config(key).as_bool().unwrap_or(default);
    let (track_fill, track_border) = match (t.skin, enabled) {
        (Skin::FluentDesign, true) => (color("#115ea3"), color("#115ea3")),
        (Skin::Material, true) => (t.accent.alpha(0.35), t.accent),
        (Skin::TokyoNight, true) => (t.accent.alpha(0.3), t.accent),
        (_, true) => (t.accent.alpha(0.22), t.accent),
        _ => (t.background, t.muted),
    };
    let track_radius = match t.skin {
        Skin::Tft | Skin::Material | Skin::FluentDesign | Skin::TokyoNight | Skin::Doki => 9.0,
        Skin::JetStream => 3.0,
        _ => 0.0,
    };
    let knob = match t.skin {
        Skin::League => el().size(8.0, 8.0).rotate(std::f32::consts::FRAC_PI_4),
        Skin::Valorant => el().size(4.0, 12.0),
        Skin::TwoXko => el().size(13.0, 10.0).rotate(0.22),
        Skin::Doki => el()
            .size(9.0, 9.0)
            .radius(2.0)
            .rotate(std::f32::consts::FRAC_PI_4),
        Skin::JetStream => el().size(8.0, 11.0).rotate(-0.25),
        _ => el().size(11.0, 11.0).radius(6.0),
    }
    .fill(match t.skin {
        Skin::FluentDesign if enabled => Color::WHITE,
        _ if enabled => t.accent,
        _ => t.muted,
    });
    button(key, title, t)
        .press_on_return()
        .role("switch")
        .checked(enabled)
        .h((t.scale - 1.0).mul_add(20.0, 32.0))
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
                .child(t.label(if enabled { "on" } else { "off" }, 13.0, t.muted))
                .child(
                    row()
                        .size(36.0, 18.0)
                        .padding(3.0)
                        .items_center()
                        .border(1.0, track_border)
                        .fill(track_fill)
                        .radius(track_radius)
                        .children(enabled.then(|| el().grow(1.0)))
                        .child(knob),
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
