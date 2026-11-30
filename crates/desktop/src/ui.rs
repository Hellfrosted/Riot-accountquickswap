use crate::{BackupAction, Deletion, Desktop, Page, assets, audio::Cue, language};
use fluent_bundle::FluentArgs;
use rune::{
    Color, Cx, El, Family, FileDialogOptions, Image, Key, Phase, ScrollSpec, SurfaceFit, TextEdit,
    TextStyle, Transition, Tx, col, el, row, text, text_input, tok::motion,
};
use serde_json::json;
use std::borrow::Cow;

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
    light: bool,
    fancy: bool,
    scale: f32,
    locale: language::Localizer,
}

fn color(value: &str) -> Color {
    rune::color::hex(value).expect("valid palette color")
}

fn ui_style(s: &Desktop) -> &str {
    match s.config("UIStyle").as_str() {
        Some(style) if game_theme(style) || matches!(style, "clean" | "fancy") => style,
        _ => "league_client",
    }
}

fn game_theme(style: &str) -> bool {
    matches!(style, "league_client" | "valorant" | "tft" | "2xko")
}

fn light_theme(s: &Desktop) -> bool {
    game_theme(ui_style(s)) && s.config("ThemeMode").as_str() == Some("light")
}

pub(crate) fn color_scheme(s: &Desktop) -> rune::ColorScheme {
    if light_theme(s) {
        rune::ColorScheme::Light
    } else {
        rune::ColorScheme::Dark
    }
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
        let light = light_theme(s);
        let [background, rail, panel, edge, foreground, muted, accent] = match (style, light) {
            ("league_client", false) => [
                "#010a13", "#060f1c", "#0b1927", "#665437", "#f0e6d2", "#a09b8c", "#c8aa6e",
            ],
            ("league_client", true) => [
                "#eee8da", "#f7f2e7", "#fffaf0", "#ad9874", "#192b36", "#57554c", "#76541d",
            ],
            ("valorant", false) => [
                "#0c141c", "#111d28", "#172530", "#4f6070", "#f7f0e8", "#b2bcc4", "#ff6877",
            ],
            ("valorant", true) => [
                "#e9e5de", "#f4efe8", "#fffaf4", "#a78e8c", "#172532", "#505962", "#aa253a",
            ],
            ("tft", false) => [
                "#150f25", "#201736", "#2b2045", "#644f87", "#faf0ff", "#c3b6d7", "#dfb5ff",
            ],
            ("tft", true) => [
                "#f1e9fa", "#faf2ff", "#fffbff", "#a58abf", "#2c1746", "#635073", "#713d9d",
            ],
            ("2xko", false) => [
                "#101413", "#191f1a", "#232b22", "#5b6b4d", "#f5f6e7", "#b8c1ad", "#d1f45c",
            ],
            ("2xko", true) => [
                "#e8ecdc", "#f1f4e8", "#fafbf3", "#87966f", "#23291b", "#536149", "#426000",
            ],
            _ => [
                "#080808", "#141414", "#191919", "#343434", "#f7f7f7", "#a9a9a9", accent,
            ],
        }
        .map(color);
        Self {
            background,
            rail,
            panel,
            edge,
            foreground,
            muted,
            accent,
            danger: color(if light { "#a92c36" } else { "#c4776b" }),
            league,
            light,
            fancy: style == "fancy",
            scale: s
                .config("TextScale")
                .as_f64()
                .unwrap_or(1.0)
                .clamp(1.0, 2.0) as f32,
            locale: s.localizer(),
        }
    }

    fn title(&self, size: f32) -> TextStyle {
        TextStyle::new(size * self.scale, 700.0).family(Family::Named(if self.league {
            "Beaufort for LOL"
        } else {
            "Raleway"
        }))
    }

    fn tr(&self, id: &str) -> Cow<'static, str> {
        self.locale.text(id)
    }

    fn message(&self, id: &str, args: FluentArgs<'_>) -> Cow<'static, str> {
        self.locale.format(id, Some(&args))
    }

    fn label(&self, id: &str, size: f32, color: Color) -> El {
        self.raw(self.tr(id), size, color)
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
    labeled_button(key, t.tr(title), t)
}

fn labeled_button(key: impl Into<String>, title: impl Into<String>, t: &Theme) -> El {
    el().key(key.into())
        .role("button")
        .label(title.into())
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
        .children(s.assets.as_ref().map(|a| {
            let logo = picture(&a.logo, SurfaceFit::Fit).size(36.0, 36.0);
            if t.light {
                logo.pixels_tint(t.foreground)
            } else {
                logo
            }
        }))
        .child(text("Riot Switcher").font(t.title(20.0)).color(t.accent));
    let links =
        [(Page::Accounts, "accounts"), (Page::Settings, "settings")].map(|(page, title)| {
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
            primary("add-account", "add-account", t)
                .checked(s.page == Page::Editor)
                .child(t.label("add-account", 16.0, t.foreground))
                .on_press_tx(|s: &mut Desktop, tx| {
                    s.show(Page::Editor);
                    tx.instant();
                }),
        )
}

fn card_art_size(t: &Theme) -> (f32, f32) {
    (
        254.0 + (t.scale - 1.0) * 106.0,
        106.0 + (t.scale - 1.0) * 12.0,
    )
}

fn card_art(image: Option<&Image>, name: &str, pbe: bool, t: &Theme) -> El {
    let channel_color = if pbe && t.league && !t.light {
        color("#92d6db")
    } else {
        t.accent
    };
    el().w_full()
        .clip_rounded(0.0)
        .gradient(t.rail, t.panel)
        .children(image.map(|image| {
            picture(image, SurfaceFit::Fill).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        }))
        .child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .gradient(Color::TRANSPARENT, Color::BLACK.alpha(0.86)),
        )
        .child(
            text(name)
                .pin(Some(10.0), None, Some(10.0), Some(8.0))
                .font(t.title(18.0))
                .color(Color::WHITE)
                .truncate(),
        )
        .child(
            el().absolute(10.0, 10.0)
                .padding(5.0)
                .fill(t.background)
                .border(1.0, channel_color.alpha(0.65))
                .child(t.label(if pbe { "pbe" } else { "live" }, 12.0, channel_color)),
        )
}

fn accounts(s: &Desktop, t: &Theme) -> El {
    let mut page = col()
        .key("accounts-page")
        .h_full()
        .w_full()
        .min_h(0.0)
        .gap(20.0)
        .child(heading("accounts", t));
    if s.profiles().is_empty() && s.store.is_some() {
        return page.child(
            col()
                .items_start()
                .gap(13.0)
                .child(t.label("no-accounts-yet", 19.0, t.muted))
                .child(t.label("accounts-onboarding", 15.0, t.muted).wrap()),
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
            let (card_width, art_height) = card_art_size(t);
            let launch_width = 86.0 + (t.scale - 1.0) * 48.0;
            let directory = profile.directory_name.clone();
            let mut card = col()
                .key(format!("profile-{}", profile.directory_name))
                .size(card_width, art_height + footer_height)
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
            let art = card_art(image, profile.display_name(), pbe, t).h(art_height);
            let info = col()
                .key(format!("manage-{}", profile.directory_name))
                .w_full()
                .h_full()
                .checked(selected)
                .role("button")
                .label(t.message(
                    "manage-account",
                    FluentArgs::from_iter([("name", profile.display_name())]),
                ))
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
                            t.raw(&profile.description, 13.0, t.muted)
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
                || t.raw(if active { "■" } else { "▷" }, 15.0, t.accent),
                |icon| {
                    picture(icon, SurfaceFit::Fit)
                        .pixels_tint(t.accent)
                        .size(14.0, 14.0)
                },
            );
            let launch = primary(
                format!("launch-{}", profile.directory_name),
                if active {
                    "stop-riot-client"
                } else {
                    "launch-riot-client"
                },
                t,
            )
            .pin(None, None, Some(8.0), Some(7.0))
            .size(launch_width, footer_height - 15.0)
            .on_hover(|s: &mut Desktop| s.play(Cue::PlayHover))
            .child(
                row().gap(5.0).items_center().child(play).child(
                    t.label(if active { "stop" } else { "play" }, 14.0, t.foreground)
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
                button("edit", "edit", t)
                    .child(t.label("edit", 15.0, t.foreground))
                    .on_press_tx(move |s: &mut Desktop, tx| {
                        s.edit(Some(index));
                        tx.instant();
                    }),
            )
            .child(action("delete", t, move |s| {
                s.delete_confirmation = Some(Deletion::One(index));
                s.play(Cue::Click);
            }));
        if index > 0 {
            actions = actions.child(action("move-left", t, move |s| s.move_selected(index, -1)));
        }
        if index + 1 < s.profiles().len() {
            actions = actions.child(action("move-right", t, move |s| s.move_selected(index, 1)));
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
                                .filter(|tier| *tier != "UNRANKED")
                                .map(Cow::Borrowed)
                                .unwrap_or_else(|| t.tr("rank-unranked"));
                            let level = profile
                                .extra
                                .get("summoner_level")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0);
                            let mut args = FluentArgs::new();
                            args.set("name", name);
                            args.set("level", level);
                            args.set("tier", tier);
                            t.raw(t.message("account-rank", args), 14.0, t.muted)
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

fn preset_title(path: &str, t: &Theme) -> Cow<'static, str> {
    let name = assets::preset_title(path);
    if !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit()) {
        t.message(
            "classic-background",
            FluentArgs::from_iter([("number", name)]),
        )
    } else {
        Cow::Owned(name)
    }
}

fn background_preview(s: &Desktop, name: &str, t: &Theme) -> El {
    let background = s.editor.profile.custom_background_image.as_str();
    let preset = assets::PRESETS
        .iter()
        .position(|(path, _)| *path == background);
    let saved = s.wallpapers.get(background);
    let default = s.assets.as_ref().map(|assets| &assets.default_background);
    let (image, title) = if let Some(upload) = &s.editor.upload {
        let title = if s.editor.gallery == assets::Gallery::TwoXko {
            upload
                .source
                .file_stem()
                .map(|name| Cow::Owned(name.to_string_lossy().into_owned()))
                .unwrap_or_else(|| t.tr("uploaded-image"))
        } else {
            t.tr("uploaded-image")
        };
        (Some(&upload.preview), title)
    } else if let Some(index) = preset {
        let image = s
            .editor
            .preset_preview
            .as_ref()
            .filter(|image| image.is_ready())
            .or(saved)
            .or_else(|| s.thumbnails.get(index));
        (image, preset_title(background, t))
    } else if let Some(image) = saved.filter(|image| image.is_ready()) {
        (Some(image), t.tr("uploaded-image"))
    } else {
        (default, t.tr("default-image"))
    };
    let (image, title) = s
        .editor
        .artwork_audition
        .as_ref()
        .map_or((image, title), |(image, title)| {
            (Some(image), Cow::Borrowed(title.as_str()))
        });
    let (width, height) = card_art_size(t);
    let pbe = s
        .editor
        .profile
        .is_pbe(s.config("UsePbe").as_bool().unwrap_or(false));
    col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    text(t.tr("card-preview"))
                        .font(t.title(17.0))
                        .color(t.accent),
                )
                .child(
                    t.raw(title, 14.0, t.foreground)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        )
        .child(
            card_art(image, name, pbe, t)
                .key("background-preview")
                .max_w(width - 2.0)
                .aspect_ratio((width - 2.0) / height)
                .self_center()
                .role("button")
                .label(t.tr("choose-an-account-background"))
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .on_press_tx(|s: &mut Desktop, tx| {
                    let group = s.editor.gallery;
                    if group == assets::Gallery::TwoXko && s.two_xko_artwork.is_empty() {
                        tx.focus("choose-2xko-folder", true);
                    } else {
                        tx.focus("artwork-grid", true);
                    }
                }),
        )
}

const ARTWORK_COLUMNS: usize = 4;

fn artwork_grid(tiles: impl IntoIterator<Item = (String, El)>) -> El {
    let (keys, elements): (Vec<_>, Vec<_>) = tiles.into_iter().unzip();
    col()
        .key("artwork-grid")
        .w_full()
        .equal_columns(ARTWORK_COLUMNS)
        .gap(8.0)
        .on_focus_within_change(|s: &mut Desktop, inside, _| {
            if !inside {
                s.editor.artwork_audition = None;
            }
        })
        .on_key(move |_: &mut Desktop, event, tx| {
            let Some(index) = keys
                .iter()
                .position(|key| Some(key.as_str()) == tx.focused())
            else {
                return false;
            };
            let next = match event.key {
                Key::Left => index.checked_sub(1),
                Key::Right => Some(index + 1),
                Key::Up => index.checked_sub(ARTWORK_COLUMNS),
                Key::Down => Some(index + ARTWORK_COLUMNS),
                Key::Home => Some(0),
                Key::End => keys.len().checked_sub(1),
                _ => return false,
            };
            if let Some(key) = next.and_then(|index| keys.get(index)) {
                tx.focus(key.clone(), true);
                tx.scroll_into_view_in("background-gallery", key.clone());
            }
            true
        })
        .children(elements)
}

fn artwork_tile(
    key: impl Into<String>,
    title: impl Into<String>,
    image: &Image,
    selected: bool,
    t: &Theme,
    select: impl Fn(&mut Desktop) + Clone + 'static,
) -> (String, El) {
    let key = key.into();
    let title = title.into();
    let preview = (image.clone(), title.clone());
    let mut tile = picture(image, SurfaceFit::Fill)
        .w_full()
        .aspect_ratio(2.25)
        .clip_rounded(0.0);
    if selected {
        tile = tile.child(
            el().absolute(4.0, 4.0)
                .padding(3.0)
                .fill(t.background)
                .child(t.raw("✓", 14.0, t.accent)),
        );
    }
    let activate = select.clone();
    let tile = labeled_button(key.clone(), &title, t)
        .checked(selected)
        .on_press(select)
        .on_key(move |s: &mut Desktop, event, tx| {
            if event.key == Key::Enter || matches!(&event.key, Key::Text(text) if text == " ") {
                if !tx.key_repeat() {
                    activate(s);
                }
                true
            } else {
                false
            }
        })
        .on_focus_change(move |s: &mut Desktop, focused, _| {
            if focused {
                s.editor.artwork_audition = Some(preview.clone());
            }
        })
        .h_fit()
        .w_full()
        .min_w(0.0)
        .padding(4.0)
        .border(1.0, if selected { t.accent } else { t.edge })
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .child(tile)
                .child(t.raw(title, 13.0, t.foreground).truncate()),
        );
    (key, tile)
}

fn two_xko_gallery(s: &Desktop, t: &Theme) -> El {
    let title = t.tr("choose-artwork-folder").into_owned();
    let browse = button("choose-2xko-folder", "choose-artwork-folder", t)
        .child(t.label("choose-artwork-folder", 15.0, t.foreground))
        .on_press_tx(move |_: &mut Desktop, tx| {
            tx.open_folder(
                FileDialogOptions {
                    title: title.clone(),
                    ..Default::default()
                },
                |s: &mut Desktop, result, _| match result {
                    Ok(Some(folder)) => {
                        s.set_config("TwoXkoArtworkFolder", json!(folder));
                        s.load_2xko_artwork();
                    }
                    Ok(None) => {}
                    Err(error) => s.error(error),
                },
            );
        });
    let mut gallery = col().w_full().gap(8.0).items_start().child(browse);
    if s.two_xko_results.is_some() || s.two_xko_artwork.is_empty() {
        let message = if s.two_xko_results.is_some() {
            "loading-backgrounds"
        } else if s.config("TwoXkoArtworkFolder").as_str().is_some() {
            "artwork-folder-empty"
        } else {
            "artwork-folder-prompt"
        };
        return gallery.child(t.label(message, 15.0, t.muted).wrap());
    }
    gallery = gallery.child(artwork_grid(s.two_xko_artwork.iter().enumerate().map(
        |(index, item)| {
            let selected = s
                .editor
                .upload
                .as_ref()
                .is_some_and(|upload| upload.source == item.path);
            let path = item.path.clone();
            artwork_tile(
                format!("2xko-artwork-{index}"),
                &item.name,
                &item.image,
                selected,
                t,
                move |s| {
                    if let Err(error) = s.upload_background(&path) {
                        s.error(error);
                    }
                },
            )
        },
    )));
    gallery
}

fn background_gallery(s: &Desktop, t: &Theme) -> El {
    let group = s.editor.gallery;
    let background = s.editor.profile.custom_background_image.as_str();
    let default_selected = s.editor.upload.is_none() && background.is_empty();
    let dialog_title = t.tr("choose-an-account-background").into_owned();
    let image_filter = t.tr("images");
    let tabs = row()
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .children(assets::Gallery::ALL.map(|tab| {
            choice(tab.message(), tab == group, t, move |s| {
                if tab == assets::Gallery::TwoXko
                    && s.editor.gallery != tab
                    && s.two_xko_artwork.is_empty()
                    && s.two_xko_results.is_none()
                {
                    s.load_2xko_artwork();
                }
                s.editor.gallery = tab;
                s.editor.artwork_audition = None;
                s.play(Cue::Navigation);
            })
        }));
    // Pending pixels never enter the view: publish the whole gallery in one frame.
    let pictures = if group == assets::Gallery::TwoXko {
        two_xko_gallery(s, t)
    } else if !s.thumbnails_ready {
        t.label("loading-backgrounds", 15.0, t.muted)
    } else {
        artwork_grid(
            assets::PRESETS
                .iter()
                .zip(&s.thumbnails)
                .filter(|((path, _), _)| assets::Gallery::for_preset(path) == Some(group))
                .map(|(&(path, _), image)| {
                    let title = preset_title(path, t);
                    let selected = s.editor.upload.is_none() && background == path;
                    artwork_tile(path, title, image, selected, t, move |s| {
                        s.select_background(path);
                    })
                }),
        )
    };
    let panel = col()
        .key("background-gallery")
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0)
        .fill(t.panel)
        .border(1.0, t.edge);
    let controls = row()
        .w_full()
        .items_center()
        .gap(8.0)
        .flex_wrap()
        .child(
            text(t.tr("card-backgrounds"))
                .font(t.title(19.0))
                .color(t.accent),
        )
        .child(el().grow(1.0))
        .child(
            row()
                .gap(8.0)
                .flex_wrap()
                .child(choice("default-image", default_selected, t, |s| {
                    s.select_background("")
                }))
                .child(
                    button("upload-background", "upload-image", t)
                        .child(t.label("upload-image", 15.0, t.foreground))
                        .on_press_tx(move |_: &mut Desktop, tx| {
                            tx.open_file(
                                FileDialogOptions {
                                    title: dialog_title.clone(),
                                    ..Default::default()
                                }
                                .filter(
                                    image_filter.clone(),
                                    &["png", "jpg", "jpeg", "webp", "svg"],
                                ),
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
        );
    let scroll = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default());
    if t.scale >= 1.5 {
        // At large text sizes the controls may wrap to several rows.
        panel.child(scroll.gap(8.0).child(controls).child(tabs).child(pictures))
    } else {
        panel
            .child(controls)
            .child(tabs)
            .child(scroll.key(group.message()).child(pictures))
    }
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
        .flex_wrap()
        .children([("live", false), ("pbe", true)].map(|(title, value)| {
            choice(title, current == Some(value), t, move |s| {
                s.editor.profile.use_pbe = Some(value);
                s.play(Cue::Toggle);
            })
        }));
    let entered_name = s.editor.name.text.trim();
    let preview_name = if entered_name.is_empty() {
        &automatic_name
    } else {
        entered_name
    };
    let details = col()
        .w_full()
        .gap(7.0)
        .child(t.label("account-name", 14.0, t.foreground))
        .child(
            input(
                "account-name",
                &s.editor.name,
                |s| &mut s.editor.name,
                true,
                t,
            )
            .placeholder(automatic_name.clone(), t.muted),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(
                    t.label("launch-channel", 14.0, t.foreground)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                )
                .child(channels),
        )
        .child(input(
            "description",
            &s.editor.description,
            |s| &mut s.editor.description,
            false,
            t,
        ));
    let content = row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(14.0)
        .child(
            col()
                .key("editor-sidebar")
                .w(310.0 + (t.scale - 1.0) * 40.0)
                .min_h(0.0)
                .padding(10.0)
                .gap(8.0)
                .fill(t.panel)
                .border(1.0, t.edge)
                .scroll(ScrollSpec::default())
                .child(background_preview(s, preview_name, t))
                .child(details),
        )
        .child(background_gallery(s, t));
    col()
        .key("editor-page")
        .h_full()
        .w_full()
        .max_w(1280.0)
        .max_h(755.0 + (t.scale - 1.0) * 145.0)
        .min_h(0.0)
        .gap(10.0)
        .child(
            text(t.tr(if s.editor.existing.is_some() {
                "edit-account"
            } else {
                "add-account"
            }))
            .font(t.title(24.0))
            .color(t.foreground),
        )
        .child(content)
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(8.0)
                .child(
                    button("cancel", "cancel", t)
                        .child(t.label("cancel", 15.0, t.foreground))
                        .on_press_tx(|s: &mut Desktop, tx| {
                            s.dismiss();
                            if s.page != Page::Editor {
                                tx.instant();
                            }
                        }),
                )
                .child(
                    primary("save-account", "save-account", t)
                        .child(t.label("save-account", 15.0, t.foreground))
                        .on_press_tx(|s: &mut Desktop, tx| {
                            s.save_editor();
                            if s.page != Page::Editor {
                                tx.instant();
                            }
                        }),
                ),
        )
}

fn pick_client(s: &mut Desktop, tx: &mut Tx) {
    let locale = s.localizer();
    let invalid = locale.text("riot-client-folder-invalid");
    tx.open_folder(
        FileDialogOptions {
            title: locale.text("select-the-riot-client-folder").into_owned(),
            ..Default::default()
        },
        move |s: &mut Desktop, result, _| match result {
            Ok(Some(path)) if path.join("RiotClientServices.exe").is_file() => {
                s.set_config("RiotClientLocation", json!(path));
            }
            Ok(Some(_)) => s.error(&invalid),
            Ok(None) => {}
            Err(error) => s.error(error),
        },
    );
}

fn pick_backup(s: &mut Desktop, tx: &mut Tx, export: bool) {
    if s.operation.is_some() || s.store.is_none() {
        return;
    }
    let locale = s.localizer();
    let mut options = FileDialogOptions {
        title: locale
            .text(if export {
                "save-riot-switcher-backup"
            } else {
                "open-riot-switcher-backup"
            })
            .into_owned(),
        ..Default::default()
    }
    .filter(locale.text("riot-switcher-backup"), &["zip"]);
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
        BackupAction::Export => ("export-account-backup", "backup-export-warning"),
        BackupAction::Restore => ("restore-account-backup", "backup-restore-warning"),
    };
    let mut panel = col()
        .key("backup-dialog")
        .role("dialog")
        .label(t.tr(title))
        .modal(true, |s: &mut Desktop| {
            s.dismiss();
        })
        .w(430.0 + (t.scale - 1.0) * 140.0)
        .padding(22.0)
        .gap(12.0)
        .fill(t.panel)
        .border(1.0, t.accent)
        .transition(Transition::scale(0.94).combined(Transition::opacity()))
        .child(text(t.tr(title)).font(t.title(22.0)).color(t.foreground))
        .child(t.label(body, 16.0, t.muted).wrap())
        .child(
            input(
                "password",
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
                "confirm-password",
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
    let status = s.status.text(t.locale);
    if !status.is_empty() {
        panel = panel.child(t.raw(status, 15.0, t.accent).wrap());
    }
    let confirm = if matches!(prompt.action, BackupAction::Export) {
        "export"
    } else {
        "restore"
    };
    panel = panel.child(
        row()
            .gap(8.0)
            .justify_end()
            .child(action("cancel", t, |s| {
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
        Page::Editor => col()
            .w_full()
            .h_full()
            .min_h(0.0)
            .items_center()
            .justify_center()
            .child(editor(s, &t)),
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
        .child(
            t.raw(s.status.text(t.locale), 14.0, t.accent)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(t.raw(concat!("v", env!("CARGO_PKG_VERSION")), 12.0, t.muted));
    let footer = if s.config("CheckForUpdates").as_bool().unwrap_or(true)
        && let Some(version) = &s.latest_version
    {
        let title = t.message(
            "update-available",
            FluentArgs::from_iter([("version", version.as_str())]),
        );
        footer.child(
            labeled_button("release-notice", title.clone(), &t)
                .child(t.raw(title, 14.0, t.foreground))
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
    if let Some(a) = s.assets.as_ref().filter(|_| t.league && !t.light) {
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
                t.message(
                    "delete-account-confirmation",
                    FluentArgs::from_iter([("name", profile.display_name())]),
                )
            }),
            Deletion::All => Some(t.tr("delete-all-confirmation")),
        };
        let title = if matches!(deletion, Deletion::All) {
            "delete-all-profiles"
        } else {
            "delete-account"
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
            .child(t.raw(message, 16.0, t.muted).wrap())
            .child(
                row()
                    .gap(8.0)
                    .justify_end()
                    .child(action("cancel", &t, |s| {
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
