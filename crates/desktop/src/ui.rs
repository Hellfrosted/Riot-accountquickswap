use crate::{BackupAction, Deletion, Desktop, Page, assets, audio::Cue, language};
use rune::{
    Color, Cx, El, Family, FileDialogOptions, Image, Phase, ScrollSpec, SurfaceFit, TextEdit,
    TextStyle, Transition, Tx, col, el, row, text, text_input, tok::motion,
};
use serde_json::json;
use std::collections::HashMap;

mod settings;
pub(crate) use settings::SettingsTab;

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
    danger: Color,
    league: bool,
    fancy: bool,
    scale: f32,
    translations: Option<&'static HashMap<String, String>>,
}

fn color(value: &str) -> Color {
    rune::color::hex(value).expect("valid palette color")
}

fn ui_style(s: &Desktop) -> &str {
    s.config("UIStyle").as_str().unwrap_or("league_client")
}

impl Theme {
    fn new(s: &Desktop) -> Self {
        let style = ui_style(s);
        let league = style == "league_client";
        let accent = s.config("AccentColor").as_str().unwrap_or("white");
        let accent = ACCENTS
            .iter()
            .find(|(key, _)| *key == accent)
            .map_or(ACCENTS[0].1, |item| item.1);
        Self {
            background: color(if league { "#010a13" } else { "#080808" }),
            rail: color(if league { "#060f1c" } else { "#141414" }),
            panel: color(if league { "#0b1927" } else { "#191919" }),
            edge: color(if league { "#665437" } else { "#343434" }),
            foreground: color(if league { "#f0e6d2" } else { "#f7f7f7" }),
            muted: color(if league { "#a09b8c" } else { "#a9a9a9" }),
            accent: color(if league { "#c8aa6e" } else { accent }),
            danger: color("#c4776b"),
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

fn heading(title: &str, t: &Theme) -> El {
    col()
        .gap(8.0)
        .child(text(t.tr(title)).font(t.title(36.0)).color(t.foreground))
        .child(el().size(52.0, 2.0).fill(t.accent))
}

fn primary(key: impl Into<String>, title: &str, t: &Theme) -> El {
    button(key, title, t)
        .gradient(t.accent.alpha(0.24), t.panel)
        .border(1.0, t.accent)
        .hover_fill(t.accent.alpha(0.33))
}

fn navigation(s: &Desktop, t: &Theme) -> El {
    let brand = row()
        .gap(10.0)
        .items_center()
        .children(
            s.assets
                .as_ref()
                .map(|a| picture(&a.logo, SurfaceFit::Fit).size(36.0, 36.0)),
        )
        .child(text("Riot Switcher").font(t.title(20.0)).color(t.accent));
    let links =
        [(Page::Accounts, "Accounts"), (Page::Settings, "Settings")].map(|(page, title)| {
            let active = s.page == page;
            button(title, title, t)
                .checked(active)
                .h(44.0 + (t.scale - 1.0) * 16.0)
                .fill(if active {
                    t.accent.alpha(0.09)
                } else {
                    Color::TRANSPARENT
                })
                .border_sides(
                    [0.0, 0.0, 2.0, 0.0],
                    if active { t.accent } else { Color::TRANSPARENT },
                )
                .child(t.label(title, 16.0, if active { t.foreground } else { t.muted }))
                .on_press_tx(move |s: &mut Desktop, tx| {
                    s.show(page);
                    tx.instant();
                })
        });
    row()
        .w_full()
        .padding(12.0)
        .gap(18.0)
        .items_center()
        .fill(t.rail)
        .border_sides([2.0, 0.0, 1.0, 0.0], t.edge)
        .child(brand)
        .child(el().grow(1.0))
        .children(links)
        .child(
            primary("Add account", "Add account", t)
                .checked(s.page == Page::Editor)
                .child(t.label("Add account", 16.0, t.foreground))
                .on_press_tx(|s: &mut Desktop, tx| {
                    s.show(Page::Editor);
                    tx.instant();
                }),
        )
}

fn accounts(s: &Desktop, t: &Theme) -> El {
    let mut page = col()
        .key("accounts-page")
        .h_full()
        .w_full()
        .min_h(0.0)
        .gap(20.0)
        .child(heading("Accounts", t));
    if s.profiles().is_empty() && s.store.is_some() {
        return page.child(
            col()
                .items_start()
                .gap(13.0)
                .child(t.label("No accounts yet", 19.0, t.muted))
                .child(
                    t.label(
                        "Add an account, then sign in once with Stay signed in checked.",
                        15.0,
                        t.muted,
                    )
                    .wrap(),
                ),
        );
    }
    let cards = row()
        .key("profile-grid")
        .w_full()
        .flex_wrap()
        .gap(14.0)
        .items_start()
        .children(s.profiles().iter().enumerate().map(|(index, profile)| {
            let active = s.owns_active_session(profile);
            let selected = s.selected == Some(index) || s.drop_target == Some(index);
            let pbe = profile.is_pbe(s.config("UsePbe").as_bool().unwrap_or(false));
            let image = s
                .wallpapers
                .get(&profile.custom_background_image)
                .or_else(|| s.assets.as_ref().map(|assets| &assets.default_background));
            let footer_height = 52.0 + (t.scale - 1.0) * 24.0;
            let art_height = 106.0 + (t.scale - 1.0) * 12.0;
            let launch_width = 86.0 + (t.scale - 1.0) * 48.0;
            let channel_color = if pbe && t.league {
                color("#92d6db")
            } else {
                t.accent
            };
            let directory = profile.directory_name.clone();
            let mut card = col()
                .key(format!("profile-{}", profile.directory_name))
                .size(254.0 + (t.scale - 1.0) * 106.0, art_height + footer_height)
                .fill(t.panel)
                .clip_rounded(if t.league { 0.0 } else { 4.0 })
                .border(1.0, if active || selected { t.accent } else { t.edge })
                .hover_border(t.accent)
                .motion(motion::SNAPPY)
                .animate_layout()
                .on_drawn_layout(move |s: &mut Desktop, rect| {
                    s.card_bounds.insert(directory.clone(), rect);
                });
            if t.fancy {
                card = card.border_gradient(1.0, t.accent.alpha(0.85), t.edge);
            }
            let art = el()
                .w_full()
                .h(art_height)
                .clip_rounded(0.0)
                .gradient(t.rail, t.panel)
                .children(image.map(|image| {
                    picture(image, SurfaceFit::Fill)
                        .w_full()
                        .h_full()
                        .absolute(0.0, 0.0)
                }))
                .child(
                    el().w_full()
                        .h_full()
                        .absolute(0.0, 0.0)
                        .gradient(Color::TRANSPARENT, t.background.alpha(0.72)),
                )
                .child(
                    el().absolute(10.0, 10.0)
                        .padding(5.0)
                        .fill(t.background.alpha(0.90))
                        .border(1.0, channel_color.alpha(0.65))
                        .child(t.label(if pbe { "PBE" } else { "LIVE" }, 12.0, channel_color)),
                );
            let info = col()
                .key(format!("manage-{}", profile.directory_name))
                .w_full()
                .h_full()
                .checked(selected)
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
                .child(art)
                .child(
                    row()
                        .w_full()
                        .h(footer_height)
                        .items_center()
                        .padding(10.0)
                        .gap(6.0)
                        .border_sides([1.0, 0.0, 0.0, 0.0], t.edge)
                        .child(
                            text(profile.display_name())
                                .font(t.title(18.0))
                                .color(t.foreground)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(el().w(launch_width)),
                );
            let image = s
                .assets
                .as_ref()
                .map(|a| if active { &a.stop } else { &a.play });
            let play = image.map_or_else(
                || t.label(if active { "■" } else { "▷" }, 15.0, t.accent),
                |icon| {
                    picture(icon, SurfaceFit::Fit)
                        .pixels_tint(t.accent)
                        .size(14.0, 14.0)
                },
            );
            let launch = primary(
                format!("launch-{}", profile.directory_name),
                if active {
                    "Stop Riot Client"
                } else {
                    "Launch Riot Client"
                },
                t,
            )
            .pin(None, None, Some(8.0), Some(7.0))
            .size(launch_width, footer_height - 15.0)
            .on_hover(|s: &mut Desktop| s.play(Cue::PlayHover))
            .child(
                row().gap(5.0).items_center().child(play).child(
                    t.label(if active { "Stop" } else { "Play" }, 14.0, t.foreground)
                        .truncate(),
                ),
            )
            .on_press(move |s: &mut Desktop| s.start_or_stop(index));
            card.child(info).child(launch)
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
            .w_full()
            .gap(8.0)
            .flex_wrap()
            .items_center()
            .child(
                button("Edit", "Edit", t)
                    .child(t.label("Edit", 15.0, t.foreground))
                    .on_press_tx(move |s: &mut Desktop, tx| {
                        s.edit(Some(index));
                        tx.instant();
                    }),
            )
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
        .min_h(if single { 42.0 } else { 56.0 })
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
        .checked(selected)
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
    let channels = row().gap(8.0).flex_wrap().children(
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
    let background = s.editor.profile.custom_background_image.as_str();
    let default_selected = s.editor.upload.is_none() && background.is_empty();
    // Pending pixels never enter the view: publish the whole gallery in one frame.
    let pictures = if !s.thumbnails_ready {
        t.label("Loading backgrounds…", 15.0, t.muted)
    } else {
        row().w_full().flex_wrap().gap(8.0).children(
            assets::PRESETS.iter().zip(&s.thumbnails).enumerate().map(
                |(index, ((path, _), image))| {
                    let title = format!("Background {}", index + 1);
                    let path = *path;
                    let selected = s.editor.upload.is_none() && background == path;
                    button(title.clone(), &title, t)
                        .checked(selected)
                        .size(116.0, 66.0)
                        .padding(3.0)
                        .border(
                            3.0,
                            if selected {
                                t.accent
                            } else {
                                Color::TRANSPARENT
                            },
                        )
                        .hover_border(if selected { t.accent } else { t.edge })
                        .child(picture(image, SurfaceFit::Fill).w_full().h_full())
                        .on_press(move |s: &mut Desktop| {
                            s.editor.profile.custom_background_image = path.into();
                            s.editor.upload = None;
                            s.play(Cue::Click);
                        })
                },
            ),
        )
    };
    let details = col()
        .w_full()
        .padding(12.0)
        .gap(6.0)
        .fill(t.panel)
        .border(1.0, t.edge)
        .child(
            text(t.tr("Account details"))
                .font(t.title(19.0))
                .color(t.accent),
        )
        .child(t.label("Account name", 15.0, t.foreground))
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
        .child(t.label("Description", 15.0, t.foreground))
        .child(input(
            "Description",
            &s.editor.description,
            |s| &mut s.editor.description,
            false,
            t,
        ))
        .child(t.label("Launch channel", 15.0, t.foreground))
        .child(channels);
    let art = col()
        .grow(1.0)
        .min_w(0.0)
        .padding(16.0)
        .gap(10.0)
        .fill(t.panel)
        .border(1.0, t.edge)
        .child(
            text(t.tr("Card background"))
                .font(t.title(19.0))
                .color(t.accent),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .items_center()
                .child(choice("Default image", default_selected, t, |s| {
                    s.editor.profile.custom_background_image.clear();
                    s.editor.upload = None;
                    s.play(Cue::Click);
                }))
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
                )
                .children(s.editor.upload.as_ref().map(|upload| {
                    el().size(116.0, 48.0)
                        .padding(3.0)
                        .border(3.0, t.accent)
                        .child(picture(&upload.preview, SurfaceFit::Fill).w_full().h_full())
                })),
        )
        .child(
            col()
                .key("background-gallery")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(10.0)
                .child(pictures),
        );
    let content = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(14.0)
        .child(
            col()
                .w(344.0 + (t.scale - 1.0) * 54.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(details),
        )
        .child(art);
    col()
        .key("editor-page")
        .h_full()
        .w_full()
        .min_h(0.0)
        .gap(18.0)
        .child(heading(
            if s.editor.existing.is_some() {
                "Edit account"
            } else {
                "Add account"
            },
            t,
        ))
        .child(content)
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(8.0)
                .child(
                    button("Cancel", "Cancel", t)
                        .child(t.label("Cancel", 15.0, t.foreground))
                        .on_press_tx(|s: &mut Desktop, tx| {
                            s.dismiss();
                            if s.page != Page::Editor {
                                tx.instant();
                            }
                        }),
                )
                .child(
                    primary("Save account", "Save account", t)
                        .child(t.label("Save account", 15.0, t.foreground))
                        .on_press_tx(|s: &mut Desktop, tx| {
                            s.save_editor();
                            if s.page != Page::Editor {
                                tx.instant();
                            }
                        }),
                ),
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
        BackupAction::Restore => (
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
        .w(430.0 + (t.scale - 1.0) * 140.0)
        .padding(22.0)
        .gap(12.0)
        .fill(t.panel)
        .border(1.0, t.accent)
        .transition(Transition::scale(0.94).combined(Transition::opacity()))
        .child(text(title).font(t.title(22.0)).color(t.foreground))
        .child(t.label(body, 16.0, t.muted).wrap())
        .child(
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
        Page::Settings => settings::view(s, &t),
    };
    let content = col()
        .grow(1.0)
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .padding(22.0)
        .child(page);
    let footer = row()
        .w_full()
        .min_h(36.0)
        .padding(8.0)
        .items_center()
        .gap(12.0)
        .fill(t.rail)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.edge)
        .child(t.raw(&s.status, 14.0, t.accent).grow(1.0).min_w(0.0).wrap())
        .child(t.raw(concat!("v", env!("CARGO_PKG_VERSION")), 12.0, t.muted));
    let footer = if s.config("CheckForUpdates").as_bool().unwrap_or(true)
        && let Some(version) = &s.latest_version
    {
        let title = format!("Update available ({version})");
        footer.child(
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
        footer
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
        if s.page == Page::Accounts {
            root = root.child(
                el().key("accounts-backdrop")
                    .pin(None, Some(0.0), Some(0.0), Some(0.0))
                    .w(880.0)
                    .child(
                        picture(&a.default_background, SurfaceFit::Fill)
                            .w_full()
                            .h_full()
                            .opacity(0.48),
                    )
                    .child(el().w_full().h_full().absolute(0.0, 0.0).linear_gradient(
                        90.0,
                        [(0.0, t.background), (0.85, t.background.alpha(0.08))],
                    ))
                    .child(
                        el().w_full()
                            .h_full()
                            .absolute(0.0, 0.0)
                            .gradient(t.background.alpha(0.02), t.background.alpha(0.87)),
                    ),
            );
        }
        root = root.child(
            picture(&a.pattern, SurfaceFit::Fill)
                .key("desktop-pattern")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .opacity(0.25),
        );
    }
    root = root.child(
        col()
            .key("desktop-shell")
            .w_full()
            .h_full()
            .child(navigation(s, &t))
            .child(content)
            .child(footer),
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
            .w(375.0 + (t.scale - 1.0) * 150.0)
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
                    .child(action(title, &t, Desktop::delete_selected).border(1.0, t.danger)),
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
