use crate::{BackupAction, Deletion, Desktop, Page, assets, audio::Cue, language};
use rune::{
    Color, Cx, El, Family, FileDialogOptions, Image, Phase, ScrollSpec, SurfaceFit, TextEdit,
    TextStyle, Transition, Tx, col, el, row, text, text_input, tok::motion,
};
use serde_json::json;
use std::collections::HashMap;

const ACCENTS: [(&str, &str); 10] = [
    ("white", "#f0e6d2"),
    ("gold", "#c8aa6e"),
    ("red", "#ff0000"),
    ("blue", "#4f8fd8"),
    ("green", "#45b878"),
    ("violet", "#9b70d8"),
    ("cyan", "#39c6c8"),
    ("orange", "#e08a3e"),
    ("pink", "#d96b9b"),
    ("gray", "#858b95"),
];

struct Theme {
    background: Color,
    rail: Color,
    panel: Color,
    edge: Color,
    foreground: Color,
    muted: Color,
    accent: Color,
    league: bool,
    fancy: bool,
    scale: f32,
    translations: Option<&'static HashMap<String, String>>,
}

fn color(value: &str) -> Color {
    rune::color::hex(value).expect("valid palette color")
}

impl Theme {
    fn new(s: &Desktop) -> Self {
        let style = s.config("UIStyle").as_str().unwrap_or("clean");
        let league = style == "league_client";
        let accent = s.config("AccentColor").as_str().unwrap_or("white");
        let accent = ACCENTS
            .iter()
            .find(|(key, _)| *key == accent)
            .map_or(ACCENTS[0].1, |item| item.1);
        Self {
            background: color(if league { "#010a13" } else { "#080808" }),
            rail: color(if league { "#091428" } else { "#141414" }),
            panel: color(if league { "#0a1420" } else { "#191919" }),
            edge: color(if league { "#6c552d" } else { "#343434" }),
            foreground: color(if league { "#f0e6d2" } else { "#f7f7f7" }),
            muted: color(if league { "#a09b8c" } else { "#a9a9a9" }),
            accent: color(if league { "#c8aa6e" } else { accent }),
            league,
            fancy: style == "fancy",
            scale: s
                .config("TextScale")
                .as_f64()
                .unwrap_or(1.0)
                .clamp(1.0, 2.0) as f32,
            translations: language::translations(
                s.config("SelectedLanguage").as_str().unwrap_or("en_US"),
            ),
        }
    }

    fn title(&self, size: f32) -> TextStyle {
        TextStyle::new(size * self.scale, 700.0).family(Family::Named(if self.league {
            "Beaufort for LOL"
        } else {
            "Raleway"
        }))
    }

    fn tr<'a>(&self, title: &'a str) -> &'a str {
        let source = match title {
            "Add account" => "Add an account",
            "Close to tray" => "Minimize on close",
            _ => title,
        };
        self.translations
            .and_then(|translations| translations.get(source))
            .map_or(title, String::as_str)
    }

    fn label(&self, value: impl Into<String>, size: f32, color: Color) -> El {
        self.raw(self.tr(&value.into()), size, color)
    }

    fn raw(&self, value: impl Into<String>, size: f32, color: Color) -> El {
        text(value.into())
            .font(TextStyle::new(size * self.scale, 500.0))
            .color(color)
    }
}

fn picture(image: &Image, fit: SurfaceFit) -> El {
    el().pixels_fit(image.pixels(), fit)
}

fn button(key: impl Into<String>, title: &str, t: &Theme) -> El {
    el().key(key.into())
        .role("button")
        .label(t.tr(title))
        .focusable(true)
        .h(36.0 + (t.scale - 1.0) * 16.0)
        .min_w(36.0)
        .padding(8.0)
        .center()
        .fill(t.panel)
        .border(1.0, t.edge)
        .radius(if t.league { 0.0 } else { 4.0 })
        .hover_fill(t.accent.alpha(0.19))
        .hover_border(t.accent)
        .motion(motion::SNAPPY)
        .on_hover(|s: &mut Desktop| s.play(Cue::Hover))
}

fn action(title: &str, t: &Theme, run: impl Fn(&mut Desktop) + 'static) -> El {
    button(title, title, t)
        .child(t.label(title, 15.0, t.foreground))
        .on_press(run)
}

fn transition() -> Transition {
    Transition::offset(0.0, 12.0).combined(Transition::opacity())
}

fn header(prefix: &str, suffix: &str, t: &Theme) -> El {
    row()
        .gap(10.0)
        .items_center()
        .child(text(t.tr(prefix)).font(t.title(40.0)).color(t.foreground))
        .child(text(t.tr(suffix)).font(t.title(40.0)).color(t.accent))
}

fn navigation(s: &Desktop, t: &Theme) -> El {
    let mut rail = col()
        .w(80.0)
        .h_full()
        .fill(t.rail)
        .items_center()
        .padding(14.0)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.edge);
    if let Some(a) = &s.assets {
        rail = rail.child(picture(&a.logo, SurfaceFit::Fit).size(40.0, 40.0));
    }
    let mut controls = col().gap(13.0).items_center();
    for (page, title, glyph, icon) in [
        (
            Page::Editor,
            "Add account",
            "+",
            s.assets.as_ref().map(|a| &a.add),
        ),
        (
            Page::Accounts,
            "Accounts",
            "⌂",
            s.assets.as_ref().map(|a| &a.home),
        ),
        (
            Page::Settings,
            "Settings",
            "⚙",
            s.assets.as_ref().map(|a| &a.settings),
        ),
    ] {
        let active = s.page == page;
        let tint = if active { t.accent } else { t.foreground };
        let content = icon.map_or_else(
            || t.label(glyph, 28.0, tint),
            |icon| {
                picture(icon, SurfaceFit::Fit)
                    .pixels_tint(tint)
                    .size(30.0, 30.0)
            },
        );
        controls = controls.child(
            button(title, title, t)
                .size(48.0, 48.0)
                .fill(if active {
                    t.accent.alpha(0.22)
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if active {
                        t.accent.alpha(0.50)
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .child(content)
                .on_press(move |s: &mut Desktop| s.show(page)),
        );
    }
    rail.child(el().grow(1.0))
        .child(controls)
        .child(el().grow(1.0))
}

fn accounts(s: &Desktop, t: &Theme) -> El {
    let mut page = col()
        .key("accounts-page")
        .h_full()
        .w_full()
        .min_h(0.0)
        .gap(20.0)
        .transition(Transition::opacity())
        .child(
            col()
                .gap(1.0)
                .child(header("Riot", "Switcher", t))
                .child(t.label(concat!("Ana · ", env!("CARGO_PKG_VERSION")), 15.0, t.muted)),
        );
    if t.league
        && let Some(a) = &s.assets
    {
        page = page.child(picture(&a.divider, SurfaceFit::Fit).size(268.0, 12.0));
    }
    if s.profiles().is_empty() && s.store.is_some() {
        return page.child(
            col()
                .items_start()
                .gap(13.0)
                .child(t.label("No accounts yet", 19.0, t.muted))
                .child(action("Add account", t, |s| s.show(Page::Editor))),
        );
    }
    let cards = row()
        .key("profile-grid")
        .w_full()
        .flex_wrap()
        .gap(14.0)
        .items_start()
        .children(s.profiles().iter().enumerate().map(|(index, profile)| {
            let active = s.config("LastRunningProfile").as_str() == Some(&profile.profile_name);
            let selected = s.selected == Some(index) || s.drop_target == Some(index);
            let pbe = profile.is_pbe(s.config("UsePbe").as_bool().unwrap_or(false));
            let image = s.wallpapers.get(&profile.custom_background_image);
            let card_height = 68.0 + (t.scale - 1.0) * 48.0;
            let directory = profile.directory_name.clone();
            let mut card = el()
                .key(format!("profile-{}", profile.directory_name))
                .size(229.0 + (t.scale - 1.0) * 84.0, card_height)
                .fill(t.panel)
                .clip_rounded(if t.league { 0.0 } else { 4.0 })
                .border(1.0, if active || selected { t.accent } else { t.edge })
                .hover_border(t.accent)
                .motion(motion::SNAPPY)
                .animate_layout()
                .transition(transition())
                .enter_delay((index.min(12) as f32) * 0.025)
                .on_drawn_layout(move |s: &mut Desktop, rect| {
                    s.card_bounds.insert(directory.clone(), rect);
                });
            if t.fancy {
                card = card.border_gradient(1.0, t.accent.alpha(0.85), t.edge);
            }
            if let Some(image) = image {
                card = card.child(
                    picture(image, SurfaceFit::Fill)
                        .w_full()
                        .h_full()
                        .absolute(0.0, 0.0)
                        .opacity(0.62),
                );
            }
            let info = col()
                .key(format!("manage-{}", profile.directory_name))
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .justify_center()
                .padding(9.0)
                .gap(1.0)
                .role("button")
                .label(format!("Manage {}", profile.display_name()))
                .focusable(true)
                .on_hover(|s: &mut Desktop| s.play(Cue::Hover))
                .on_press(move |s: &mut Desktop| {
                    s.selected = if s.selected == Some(index) {
                        None
                    } else {
                        Some(index)
                    };
                    s.play(Cue::Click);
                })
                .on_secondary_press(move |s: &mut Desktop, _, _| {
                    s.selected = Some(index);
                })
                .on_drag(move |s: &mut Desktop, drag, tx| {
                    if s.operation.is_some() {
                        return;
                    }
                    let travel = drag.dx.hypot(drag.dy);
                    match drag.phase {
                        Phase::Down => {}
                        Phase::Move => {
                            s.drop_target = (travel >= 8.0)
                                .then(|| s.card_at(drag.window_point()))
                                .flatten();
                        }
                        Phase::Up => {
                            s.drop_target = None;
                            if travel >= 8.0
                                && !drag.cancelled()
                                && let Some(target) = s
                                    .card_at(drag.window_point())
                                    .filter(|target| *target != index)
                            {
                                s.reorder(index, target);
                                tx.animated();
                            }
                        }
                    }
                })
                .child(
                    t.raw(profile.display_name(), 21.0, t.foreground)
                        .w_full()
                        .truncate(),
                )
                .child(t.label(if pbe { "PBE" } else { "LIVE" }, 11.0, t.foreground));
            let image = s
                .assets
                .as_ref()
                .map(|a| if active { &a.stop } else { &a.play });
            let play = image.map_or_else(
                || t.label(if active { "■" } else { "▷" }, 23.0, t.foreground),
                |icon| picture(icon, SurfaceFit::Fit).size(20.0, 20.0),
            );
            let play = el()
                .key(format!("launch-{}", profile.directory_name))
                .role("button")
                .label(if active {
                    "Stop Riot Client"
                } else {
                    "Launch Riot Client"
                })
                .focusable(true)
                .size(51.0, card_height)
                .center()
                .fill(Color::BLACK.alpha(0.38))
                .hover_fill(t.accent.alpha(0.33))
                .motion(motion::SNAPPY)
                .on_hover(|s: &mut Desktop| s.play(Cue::PlayHover))
                .child(play)
                .on_press(move |s: &mut Desktop| s.start_or_stop(index));
            card.child(
                row()
                    .w_full()
                    .h_full()
                    .fill(Color::BLACK.alpha(0.32))
                    .child(info)
                    .child(play),
            )
        }));
    page = page.child(
        col()
            .w_full()
            .min_h(0.0)
            .grow(1.0)
            .scroll(ScrollSpec::default())
            .child(cards),
    );
    if let Some(index) = s.selected
        && let Some(profile) = s.profiles().get(index)
    {
        let mut actions = row()
            .gap(8.0)
            .items_center()
            .child(action("Edit", t, move |s| s.edit(Some(index))))
            .child(action("Delete", t, move |s| {
                s.delete_confirmation = Some(Deletion::One(index));
                s.play(Cue::Click);
            }));
        if index > 0 {
            actions = actions.child(action("Move left", t, move |s| s.move_selected(index, -1)));
        }
        if index + 1 < s.profiles().len() {
            actions = actions.child(action("Move right", t, move |s| s.move_selected(index, 1)));
        }
        page = page.child(
            col()
                .padding(12.0)
                .gap(8.0)
                .fill(t.panel)
                .border(1.0, t.edge)
                .child(t.raw(profile.display_name(), 18.0, t.accent))
                .children(
                    profile
                        .extra
                        .get("summoner_name")
                        .and_then(serde_json::Value::as_str)
                        .map(|name| {
                            let tier = profile
                                .extra
                                .get("rank_tier")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("UNRANKED");
                            let level = profile
                                .extra
                                .get("summoner_level")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0);
                            t.raw(format!("{name} · Level {level} · {tier}"), 14.0, t.muted)
                        }),
                )
                .child(t.raw(&profile.description, 14.0, t.muted).wrap())
                .child(actions),
        );
    }
    page
}

fn input(
    name: &str,
    edit: &TextEdit,
    bind: fn(&mut Desktop) -> &mut TextEdit,
    single: bool,
    t: &Theme,
) -> El {
    let field = text_input(edit, TextStyle::new(17.0 * t.scale, 500.0))
        .key(name)
        .label(t.tr(name))
        .w_full()
        .min_h(if single { 42.0 } else { 64.0 })
        .padding(8.0)
        .color(t.foreground)
        .fill(t.panel)
        .border(1.0, t.edge)
        .placeholder(t.tr(name), t.muted)
        .on_edit(bind);
    if single { field.single_line() } else { field }
}

fn choice(title: &str, selected: bool, t: &Theme, set: impl Fn(&mut Desktop) + 'static) -> El {
    action(title, t, set)
        .border(1.0, if selected { t.accent } else { t.edge })
        .fill(if selected {
            t.accent.alpha(0.14)
        } else {
            t.panel
        })
}

fn editor(s: &Desktop, t: &Theme) -> El {
    let automatic_name = if s.editor.existing.is_some() {
        s.editor.profile.display_name().to_owned()
    } else {
        s.store
            .as_ref()
            .map_or_else(String::new, crate::store::Store::next_account_name)
    };
    let current = s.editor.profile.use_pbe;
    let channels = row()
        .gap(8.0)
        .items_center()
        .child(t.label("Launch channel", 16.0, t.muted))
        .children(
            [
                ("Default", None),
                ("LIVE", Some(false)),
                ("PBE", Some(true)),
            ]
            .into_iter()
            .map(|(title, value)| {
                choice(title, current == value, t, move |s| {
                    s.editor.profile.use_pbe = value;
                    s.play(Cue::Toggle);
                })
            }),
        );
    let pictures =
        row().w_full().flex_wrap().gap(8.0).children(
            assets::PRESETS.iter().zip(&s.thumbnails).enumerate().map(
                |(index, ((path, _), image))| {
                    let title = format!("Background {}", index + 1);
                    let path = *path;
                    button(title.clone(), &title, t)
                        .size(108.0, 58.0)
                        .padding(0.0)
                        .border(
                            2.0,
                            if s.editor.upload.is_none()
                                && s.editor.profile.custom_background_image == path
                            {
                                t.accent
                            } else {
                                t.edge
                            },
                        )
                        .child(picture(image, SurfaceFit::Fill).w_full().h_full())
                        .on_press(move |s: &mut Desktop| {
                            s.editor.profile.custom_background_image = path.into();
                            s.editor.upload = None;
                            s.play(Cue::Click);
                        })
                },
            ),
        );
    let content = col()
        .w_full()
        .max_w(1000.0)
        .gap(13.0)
        .child(
            input(
                "Account name",
                &s.editor.name,
                |s| &mut s.editor.name,
                true,
                t,
            )
            .placeholder(automatic_name, t.muted),
        )
        .child(input(
            "Description",
            &s.editor.description,
            |s| &mut s.editor.description,
            false,
            t,
        ))
        .child(channels)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(t.label("Card background", 16.0, t.muted))
                .child(choice(
                    "Default image",
                    s.editor.upload.is_none()
                        && s.editor.profile.custom_background_image.is_empty(),
                    t,
                    |s| {
                        s.editor.profile.custom_background_image.clear();
                        s.editor.upload = None;
                        s.play(Cue::Click);
                    },
                ))
                .child(
                    button("upload-background", "Upload image", t)
                        .child(t.label("Upload image", 15.0, t.foreground))
                        .on_press_tx(|_: &mut Desktop, tx| {
                            tx.open_file(
                                FileDialogOptions {
                                    title: "Choose an account background".into(),
                                    ..Default::default()
                                }
                                .filter("Images", &["png", "jpg", "jpeg", "webp", "svg"]),
                                |s: &mut Desktop, result, _| match result {
                                    Ok(Some(path)) => {
                                        if let Err(error) = s.upload_background(&path) {
                                            s.error(error);
                                        }
                                    }
                                    Ok(None) => {}
                                    Err(error) => s.error(error),
                                },
                            );
                        }),
                ),
        )
        .child(pictures);
    let content = if let Some(upload) = &s.editor.upload {
        content.child(picture(&upload.preview, SurfaceFit::Fill).size(230.0, 95.0))
    } else {
        content
    };
    col()
        .key("editor-page")
        .h_full()
        .w_full()
        .min_h(0.0)
        .gap(18.0)
        .transition(transition())
        .child(header(
            if s.editor.existing.is_some() {
                "Edit"
            } else {
                "Add"
            },
            "account",
            t,
        ))
        .child(
            col()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(content),
        )
        .child(
            row()
                .gap(8.0)
                .child(action("Cancel", t, |s| {
                    s.dismiss();
                }))
                .child(action("Save account", t, Desktop::save_editor)),
        )
}

fn settings(s: &Desktop, t: &Theme) -> El {
    let default_pbe = s.config("UsePbe").as_bool().unwrap_or(false);
    let audio = s.config("AppAudioEnabled").as_bool().unwrap_or(true);
    let style = s.config("UIStyle").as_str().unwrap_or("clean");
    let accent = s.config("AccentColor").as_str().unwrap_or("white");
    let location = s
        .config("RiotClientLocation")
        .as_str()
        .unwrap_or("No folder selected");
    let options = col()
        .gap(15.0)
        .w_full()
        .max_w(880.0)
        .child(t.label("Riot Client location", 17.0, t.foreground))
        .child(
            row()
                .gap(10.0)
                .items_center()
                .child(
                    button("select-riot-client", "Browse folders", t)
                        .child(t.label("Browse folders", 15.0, t.foreground))
                        .on_press_tx(pick_client),
                )
                .child(t.raw(location, 14.0, t.muted)),
        )
        .child(t.label("Default channel", 17.0, t.foreground))
        .child(
            row()
                .gap(8.0)
                .child(choice("LIVE", !default_pbe, t, |s| {
                    s.set_config("UsePbe", json!(false))
                }))
                .child(choice("PBE", default_pbe, t, |s| {
                    s.set_config("UsePbe", json!(true))
                })),
        )
        .child(t.label("App audio", 17.0, t.foreground))
        .child(
            row()
                .gap(8.0)
                .child(choice("On", audio, t, |s| {
                    s.set_config("AppAudioEnabled", json!(true));
                    s.play(Cue::Toggle);
                }))
                .child(choice("Off", !audio, t, |s| {
                    s.set_config("AppAudioEnabled", json!(false))
                })),
        )
        .child(t.label("Appearance", 17.0, t.foreground))
        .child(
            row().gap(8.0).children(
                [
                    ("Clean", "clean"),
                    ("Fancy", "fancy"),
                    ("League Client", "league_client"),
                ]
                .into_iter()
                .map(|(title, value)| {
                    choice(title, style == value, t, move |s| {
                        s.set_config("UIStyle", json!(value))
                    })
                }),
            ),
        )
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .children(ACCENTS.into_iter().map(|(key, tint)| {
                    button(key, key, t)
                        .size(34.0, 34.0)
                        .fill(color(tint))
                        .border(2.0, if accent == key { t.foreground } else { t.edge })
                        .on_press(move |s: &mut Desktop| s.set_config("AccentColor", json!(key)))
                })),
        )
        .child(t.label("Window", 17.0, t.foreground))
        .child(toggle(s, t, "Close to tray", "CloseToTray", false))
        .child(toggle(s, t, "Appear offline", "AppearOffline", false))
        .child(toggle(s, t, "Check for updates", "CheckForUpdates", true))
        .child(t.label("Window size", 15.0, t.muted))
        .child(
            row().gap(8.0).flex_wrap().children(
                [
                    (1280, 720),
                    (1600, 900),
                    (1920, 1080),
                    (2560, 1080),
                    (3440, 1440),
                    (3840, 1600),
                    (5120, 1440),
                    (5120, 2160),
                ]
                .into_iter()
                .map(|(w, h)| {
                    let title = format!("{w} × {h}");
                    button(title.clone(), &title, t)
                        .child(t.label(title, 15.0, t.foreground))
                        .on_press_tx(move |_: &mut Desktop, tx| {
                            tx.resize_window((w as f32, h as f32))
                        })
                }),
            ),
        )
        .child(appearance(s, t))
        .child(t.label("Shared settings", 17.0, t.foreground))
        .child(toggle(
            s,
            t,
            "Sync settings",
            "SyncSettingsEnabled",
            [
                "SyncGameSettings",
                "SyncRiotClientSettings",
                "SyncTftSettings",
                "SyncValorantSettings",
            ]
            .into_iter()
            .any(|key| s.config(key).as_bool().unwrap_or(false)),
        ))
        .child(toggle(
            s,
            t,
            "Riot Client preferences",
            "SyncRiotClientSettings",
            false,
        ))
        .child(toggle(
            s,
            t,
            "League of Legends preferences",
            "SyncGameSettings",
            false,
        ))
        .child(league_source_options(s, t))
        .child(toggle(s, t, "TFT video", "SyncTftSettings", false))
        .child(toggle(
            s,
            t,
            "VALORANT video",
            "SyncValorantSettings",
            false,
        ))
        .child(t.label("Account backups", 17.0, t.foreground))
        .child(
            row()
                .gap(8.0)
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
        )
        .child(t.label("Maintenance", 17.0, t.foreground))
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(action("Clean logs", t, Desktop::clean_logs))
                .child(action("Start Vanguard", t, |s| s.change_vanguard(true)))
                .child(action("Stop Vanguard", t, |s| s.change_vanguard(false)))
                .child(action("Delete all profiles", t, |s| {
                    if s.operation.is_none() && !s.profiles().is_empty() {
                        s.delete_confirmation = Some(Deletion::All);
                    }
                })),
        );
    col()
        .key("settings-page")
        .w_full()
        .h_full()
        .min_h(0.0)
        .gap(18.0)
        .transition(transition())
        .child(header("Settings", "", t))
        .child(
            col()
                .w_full()
                .min_h(0.0)
                .grow(1.0)
                .scroll(ScrollSpec::default())
                .child(options),
        )
}

fn appearance(s: &Desktop, t: &Theme) -> El {
    let locale = s.config("SelectedLanguage").as_str().unwrap_or("en_US");
    col()
        .gap(10.0)
        .child(t.label("Language", 17.0, t.foreground))
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .children(language::LANGUAGES.into_iter().map(|(value, title)| {
                    choice(title, locale == value, t, move |s| {
                        s.set_config("SelectedLanguage", json!(value))
                    })
                })),
        )
        .child(t.label("Text size", 17.0, t.foreground))
        .child(
            row().gap(8.0).flex_wrap().children(
                [1.0_f32, 1.15, 1.25, 1.5, 1.75, 2.0]
                    .into_iter()
                    .map(|value| {
                        choice(
                            &format!("{:.0}%", value * 100.0),
                            t.scale == value,
                            t,
                            move |s| s.set_config("TextScale", json!(value)),
                        )
                    }),
            ),
        )
}

fn toggle(s: &Desktop, t: &Theme, title: &str, key: &'static str, default: bool) -> El {
    let enabled = s.config(key).as_bool().unwrap_or(default);
    button(key, title, t)
        .role("switch")
        .checked(enabled)
        .child(t.label(
            format!("{title} · {}", if enabled { "On" } else { "Off" }),
            15.0,
            t.foreground,
        ))
        .on_press(move |s: &mut Desktop| {
            s.set_config(key, json!(!enabled));
            if key == "CheckForUpdates" && !enabled {
                s.check_updates();
            }
            s.play(Cue::Toggle);
        })
}

fn league_source_options(s: &Desktop, t: &Theme) -> El {
    let selected = s
        .store
        .as_ref()
        .and_then(crate::preferences::source_profile)
        .map(|profile| profile.directory_name.as_str());
    col()
        .gap(6.0)
        .child(t.label("League settings source", 15.0, t.muted))
        .child(
            row()
                .gap(6.0)
                .flex_wrap()
                .children(s.profiles().iter().map(|profile| {
                    let dir = profile.directory_name.clone();
                    choice(
                        &profile.profile_name,
                        selected == Some(dir.as_str()),
                        t,
                        move |s| {
                            s.set_config("SharedSettingsSourceDirectory", json!(dir));
                            s.play(Cue::Toggle);
                        },
                    )
                })),
        )
}

fn pick_client(_: &mut Desktop, tx: &mut Tx) {
    tx.open_folder(
        FileDialogOptions {
            title: "Select the Riot Client folder".into(),
            ..Default::default()
        },
        |s: &mut Desktop, result, _| match result {
            Ok(Some(path)) if path.join("RiotClientServices.exe").is_file() => {
                s.set_config("RiotClientLocation", json!(path));
            }
            Ok(Some(_)) => s.error("Select the folder containing RiotClientServices.exe."),
            Ok(None) => {}
            Err(error) => s.error(error),
        },
    );
}

fn pick_backup(s: &mut Desktop, tx: &mut Tx, export: bool) {
    if s.operation.is_some() || s.store.is_none() {
        return;
    }
    let mut options = FileDialogOptions {
        title: if export {
            "Save Riot Switcher backup"
        } else {
            "Open Riot Switcher backup"
        }
        .into(),
        ..Default::default()
    }
    .filter("Riot Switcher backup", &["zip"]);
    let answer = move |s: &mut Desktop, result: rune::FileDialogResult, _: &mut Tx| match result {
        Ok(Some(path)) => s.prepare_backup(path, export),
        Ok(None) => {}
        Err(error) => s.error(error),
    };
    if export {
        options.file_name = Some("RiotSwitcher_Backup.zip".into());
        tx.save_file(options, answer);
    } else {
        tx.open_file(options, answer);
    }
}

fn backup_dialog(s: &Desktop, t: &Theme) -> Option<El> {
    let prompt = s.backup_prompt.as_ref()?;
    let (title, body) = match prompt.action {
        BackupAction::Export => (
            "Export account backup",
            "This backup includes sign-in sessions.",
        ),
        BackupAction::Restore(1) => (
            "Restore older backup",
            "This backup uses the old unprotected format. Restoring replaces the current accounts and saved sessions.",
        ),
        BackupAction::Restore(_) => (
            "Restore account backup",
            "Restoring replaces the current accounts and saved sessions.",
        ),
    };
    let mut panel = col()
        .key("backup-dialog")
        .role("dialog")
        .label(title)
        .modal(true, |s: &mut Desktop| {
            s.dismiss();
        })
        .w(430.0)
        .padding(22.0)
        .gap(12.0)
        .fill(t.panel)
        .border(1.0, t.accent)
        .transition(Transition::scale(0.94).combined(Transition::opacity()))
        .child(text(title).font(t.title(22.0)).color(t.foreground))
        .child(t.label(body, 16.0, t.muted).wrap());
    if !matches!(prompt.action, BackupAction::Restore(1)) {
        panel = panel.child(
            input(
                "Password",
                &prompt.password,
                |s| {
                    &mut s
                        .backup_prompt
                        .as_mut()
                        .expect("open backup dialog")
                        .password
                },
                true,
                t,
            )
            .secure(),
        );
    }
    if matches!(prompt.action, BackupAction::Export) {
        panel = panel.child(
            input(
                "Confirm password",
                &prompt.confirmation,
                |s| {
                    &mut s
                        .backup_prompt
                        .as_mut()
                        .expect("open backup dialog")
                        .confirmation
                },
                true,
                t,
            )
            .secure(),
        );
    }
    if !s.status.is_empty() {
        panel = panel.child(t.label(&s.status, 15.0, t.accent).wrap());
    }
    let confirm = if matches!(prompt.action, BackupAction::Export) {
        "Export"
    } else {
        "Restore"
    };
    panel = panel.child(
        row()
            .gap(8.0)
            .justify_end()
            .child(action("Cancel", t, |s| {
                s.dismiss();
            }))
            .child(action(confirm, t, Desktop::confirm_backup)),
    );
    Some(
        el().key("backup-scrim")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.66))
            .center()
            .child(panel),
    )
}

pub fn view(s: &Desktop, _: &mut Cx<Desktop>) -> El {
    let t = Theme::new(s);
    let page = match s.page {
        Page::Accounts => accounts(s, &t),
        Page::Editor => editor(s, &t),
        Page::Settings => settings(s, &t),
    };
    let content = col()
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .padding(30.0)
        .gap(12.0)
        .child(col().grow(1.0).min_h(0.0).child(page));
    let content = if s.status.is_empty() {
        content
    } else {
        content.child(t.label(&s.status, 15.0, t.accent).wrap())
    };
    let content = if s.config("CheckForUpdates").as_bool().unwrap_or(true)
        && let Some(version) = &s.latest_version
    {
        let title = format!("Update available ({version})");
        content.child(
            button("release-notice", &title, &t)
                .child(t.label(title, 14.0, t.foreground))
                .on_press_tx(|s: &mut Desktop, tx| {
                    if let Err(error) =
                        tx.open_url("https://github.com/arthiee4/RiotSwitcher/releases/latest")
                    {
                        s.error(error);
                    }
                }),
        )
    } else {
        content
    };
    let mut root = el()
        .key("desktop")
        .w_full()
        .h_full()
        .fill(t.background)
        .on_layout_tx(|s: &mut Desktop, [_, _, w, h], tx| {
            let size = (w.round(), h.round());
            if s.dimensions != Some(size) {
                s.dimensions = Some(size);
                s.save_geometry_at = Some(tx.clock() + 0.5);
                tx.request_poll();
            }
        });
    if t.league
        && let Some(a) = &s.assets
    {
        root = root.child(
            picture(&a.pattern, SurfaceFit::Fill)
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .opacity(0.25),
        );
    }
    root = root.child(
        row()
            .w_full()
            .h_full()
            .child(navigation(s, &t))
            .child(content),
    );
    if let Some(deletion) = s.delete_confirmation {
        let message = match deletion {
            Deletion::One(index) => s.profiles().get(index).map(|profile| {
                format!(
                    "Delete {} and its saved Riot session?",
                    profile.profile_name
                )
            }),
            Deletion::All => Some("Delete all accounts and their saved Riot sessions?".into()),
        };
        let title = if matches!(deletion, Deletion::All) {
            "Delete all profiles"
        } else {
            "Delete account"
        };
        let Some(message) = message else { return root };
        let dialog = col()
            .key("delete-dialog")
            .role("dialog")
            .label(t.tr(title))
            .modal(true, |s: &mut Desktop| {
                s.dismiss();
            })
            .padding(22.0)
            .w(375.0)
            .gap(13.0)
            .transition(Transition::scale(0.94).combined(Transition::opacity()))
            .fill(t.panel)
            .border(1.0, t.accent)
            .child(text(t.tr(title)).font(t.title(22.0)).color(t.foreground))
            .child(t.label(message, 16.0, t.muted).wrap())
            .child(
                row()
                    .gap(8.0)
                    .justify_end()
                    .child(action("Cancel", &t, |s| {
                        s.dismiss();
                    }))
                    .child(action(title, &t, Desktop::delete_selected)),
            );
        root = root.child(
            el().key("delete-scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::BLACK.alpha(0.66))
                .center()
                .child(dialog),
        );
    }
    if let Some(dialog) = backup_dialog(s, &t) {
        root = root.child(dialog);
    }
    root
}
