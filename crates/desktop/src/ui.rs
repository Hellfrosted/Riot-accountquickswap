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

fn selected_accent(s: &Desktop) -> (&'static str, &'static str) {
    let configured = s.config("AccentColor");
    ACCENTS
        .into_iter()
        .find(|(key, _)| configured.as_str() == Some(*key))
        .unwrap_or(ACCENTS[0])
}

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Skin {
    League,
    Valorant,
    Tft,
    TwoXko,
    Neutral,
}

impl Skin {
    fn from_style(style: &str) -> Self {
        match style {
            "league_client" => Self::League,
            "valorant" => Self::Valorant,
            "tft" => Self::Tft,
            "2xko" => Self::TwoXko,
            _ => Self::Neutral,
        }
    }
}

struct Theme {
    skin: Skin,
    background: Color,
    rail: Color,
    panel: Color,
    edge: Color,
    foreground: Color,
    muted: Color,
    accent: Color,
    danger: Color,
    light: bool,
    fancy: bool,
    scale: f32,
    locale: language::Localizer,
}

fn color(value: &str) -> Color {
    rune::color::hex(value).expect("valid palette color")
}

#[cfg(test)]
#[test]
fn game_theme_palettes_keep_text_and_edges_distinguishable() {
    fn luminance(color: Color) -> f32 {
        // Rune stores RGB channels in linear sRGB.
        0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b
    }

    let mut desktop = Desktop::open_mode(true);
    for mode in ["light", "dark"] {
        desktop.set_config("ThemeMode", json!(mode));
        for style in ["league_client", "valorant", "tft", "2xko"] {
            let theme = Theme::for_style(&desktop, style);
            assert_eq!(theme.light, mode == "light");
            for (surface_name, surface) in [
                ("background", theme.background),
                ("rail", theme.rail),
                ("panel", theme.panel),
            ] {
                let bg = luminance(surface);
                for (name, color, minimum) in [
                    ("foreground", theme.foreground, 4.5),
                    ("muted", theme.muted, 4.5),
                    ("accent", theme.accent, 4.5),
                    ("edge", theme.edge, 3.0),
                ] {
                    let fg = luminance(color);
                    let ratio = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
                    assert!(
                        ratio >= minimum,
                        "{style}/{mode} {name} on {surface_name}: {ratio:.2}:1 < {minimum}:1"
                    );
                }
            }
        }
    }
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
        Self::for_style(s, ui_style(s))
    }

    fn for_style(s: &Desktop, style: &str) -> Self {
        let skin = Skin::from_style(style);
        let (_, accent) = selected_accent(s);
        let light = game_theme(style) && s.config("ThemeMode").as_str() == Some("light");
        let [background, rail, panel, edge, foreground, muted, accent] = match (style, light) {
            ("league_client", false) => [
                "#010a13", "#060f1c", "#0b1927", "#746349", "#f0e6d2", "#a09b8c", "#c8aa6e",
            ],
            ("league_client", true) => [
                "#eee8da", "#f7f2e7", "#fffaf0", "#938163", "#192b36", "#57554c", "#76541d",
            ],
            ("valorant", false) => [
                "#0c141c", "#111d28", "#172530", "#61707e", "#f7f0e8", "#b2bcc4", "#ff6877",
            ],
            ("valorant", true) => [
                "#e9e5de", "#f4efe8", "#fffaf4", "#937d7b", "#172532", "#505962", "#aa253a",
            ],
            ("tft", false) => [
                "#081b23", "#102a35", "#153745", "#5f8290", "#eefaff", "#b4cfd7", "#80ddff",
            ],
            ("tft", true) => [
                "#deeff1", "#ecf9f8", "#f7ffff", "#718b92", "#163440", "#405e67", "#01648b",
            ],
            ("2xko", false) => [
                "#151617", "#202123", "#252729", "#6e7270", "#f8f9ef", "#bcc4bc", "#d5f74e",
            ],
            ("2xko", true) => [
                "#e8ecdc", "#f1f4e8", "#fafbf3", "#7c8a66", "#23291b", "#536149", "#426000",
            ],
            _ => [
                "#080808", "#141414", "#191919", "#343434", "#f7f7f7", "#a9a9a9", accent,
            ],
        }
        .map(color);
        Self {
            skin,
            background,
            rail,
            panel,
            edge,
            foreground,
            muted,
            accent,
            danger: color(if light { "#a92c36" } else { "#c4776b" }),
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
        let (weight, family) = match self.skin {
            Skin::League => (700.0, "Beaufort for LOL"),
            Skin::Valorant => (800.0, "Spiegel"),
            Skin::Tft | Skin::Neutral => (700.0, "Raleway"),
            Skin::TwoXko => (900.0, "Segoe UI Black"),
        };
        TextStyle::new(size * self.scale, weight).family(Family::Named(family))
    }

    fn radius(&self) -> f32 {
        match self.skin {
            Skin::League | Skin::Valorant | Skin::TwoXko => 0.0,
            Skin::Tft => 12.0,
            Skin::Neutral => 4.0,
        }
    }

    fn panel(&self, view: El) -> El {
        let view = view.fill(self.panel).radius(self.radius());
        match self.skin {
            Skin::Valorant => view.border_sides([0.0, 0.0, 1.0, 3.0], self.edge),
            Skin::TwoXko => view.border_sides([3.0, 0.0, 0.0, 0.0], self.edge),
            _ => view.border(1.0, self.edge),
        }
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
    let button = el()
        .key(key.into())
        .role("button")
        .label(title.into())
        .focusable(true)
        .h(36.0 + (t.scale - 1.0) * 16.0)
        .min_w(36.0)
        .padding(8.0)
        .center()
        .hover_fill(t.accent.alpha(0.19))
        .hover_border(t.accent)
        .motion(motion::SNAPPY)
        .on_hover(|s: &mut Desktop| s.play(Cue::Hover));
    t.panel(button)
}

fn action(title: &str, t: &Theme, run: impl Fn(&mut Desktop) + 'static) -> El {
    button(title, title, t)
        .child(t.label(title, 15.0, t.foreground))
        .on_press(run)
}

fn heading(title: &str, t: &Theme) -> El {
    let name = t.tr(title);
    let name = if matches!(t.skin, Skin::Valorant | Skin::TwoXko) {
        Cow::Owned(name.to_uppercase())
    } else {
        name
    };
    let label = text(name).font(t.title(36.0)).color(t.foreground).wrap();
    match t.skin {
        Skin::Valorant => row()
            .items_center()
            .gap(12.0)
            .child(el().size(4.0, 30.0).fill(t.accent))
            .child(label),
        Skin::Tft => row()
            .items_center()
            .gap(12.0)
            .child(
                el().size(13.0, 13.0)
                    .border(2.0, t.accent)
                    .rotate(std::f32::consts::FRAC_PI_4),
            )
            .child(label),
        Skin::TwoXko => row()
            .items_center()
            .gap(12.0)
            .child(el().size(24.0, 7.0).fill(t.accent).rotate(-0.35))
            .child(label)
            .child(el().grow(1.0).h(4.0).fill(t.edge)),
        _ => col()
            .gap(8.0)
            .child(label)
            .child(el().size(52.0, 2.0).fill(t.accent)),
    }
}

fn primary(key: impl Into<String>, title: &str, t: &Theme) -> El {
    let button = button(key, title, t).border(1.0, t.accent);
    match t.skin {
        Skin::Valorant | Skin::TwoXko => button.fill(t.accent).hover_fill(t.accent.alpha(0.83)),
        Skin::Tft => button
            .gradient(t.accent.alpha(0.42), t.rail)
            .hover_fill(t.accent.alpha(0.32)),
        _ => button
            .gradient(t.accent.alpha(0.24), t.panel)
            .hover_fill(t.accent.alpha(0.33)),
    }
}

fn primary_ink(t: &Theme) -> Color {
    match t.skin {
        Skin::Valorant if t.light => Color::WHITE,
        Skin::Valorant => color("#1b1217"),
        Skin::TwoXko if t.light => Color::WHITE,
        Skin::TwoXko => color("#161814"),
        _ => t.foreground,
    }
}

fn navigation(s: &Desktop, t: &Theme) -> El {
    let wordmark = text("Riot Switcher")
        .font(t.title(18.0))
        .color(t.accent)
        .wrap();
    let brand = row()
        .gap(8.0)
        .items_center()
        .children(s.assets.as_ref().map(|a| {
            let logo = picture(&a.logo, SurfaceFit::Fit).size(32.0, 32.0);
            if t.light {
                logo.pixels_tint(t.foreground)
            } else {
                logo
            }
        }))
        .child(if t.skin == Skin::Tft {
            wordmark.grow(1.0).min_w(0.0)
        } else {
            wordmark
        });
    let add = primary("add-account", "add-account", t)
        .press_on_return()
        .checked(s.page == Page::Editor)
        .child(t.label("add-account", 15.0, primary_ink(t)).wrap())
        .on_press_tx(|s: &mut Desktop, tx| {
            s.show(Page::Editor);
            if s.page == Page::Editor && tx.focus_visible() {
                tx.focus("account-name", true);
            }
            tx.instant();
        });
    let links =
        [(Page::Accounts, "accounts"), (Page::Settings, "settings")].map(|(page, title)| {
            let active = s.page == page;
            let ink = if active { t.accent } else { t.muted };
            let link = button(title, title, t)
                .press_on_return()
                .checked(active)
                .fill(t.accent.alpha(if active { 0.12 } else { 0.0 }))
                .child(text(t.tr(title)).font(t.title(15.0)).color(ink).wrap())
                .on_press_tx(move |s: &mut Desktop, tx| {
                    s.show(page);
                    tx.instant();
                });
            match t.skin {
                Skin::Tft => link.w_full().justify_start().border(1.0, ink.alpha(0.5)),
                Skin::Valorant => link.border_sides([2.0, 0.0, 0.0, 0.0], ink),
                Skin::TwoXko => link
                    .border_sides([0.0, 0.0, 0.0, 3.0], ink)
                    .pl(13.0)
                    .pr(13.0),
                _ => link.border_sides(
                    [0.0, 0.0, 2.0, 0.0],
                    if active { ink } else { Color::TRANSPARENT },
                ),
            }
        });
    match t.skin {
        Skin::Tft => col()
            .w(163.0 + 58.0 * (t.scale - 1.0))
            .min_w(163.0 + 58.0 * (t.scale - 1.0))
            .h_full()
            .gap(12.0)
            .padding(12.0)
            .fill(t.rail)
            .border_sides([0.0, 1.0, 0.0, 0.0], t.edge)
            .child(brand)
            .children(links)
            .child(el().grow(1.0))
            .child(add.w_full().min_h(46.0)),
        _ => {
            let bar = row()
                .w_full()
                .padding(10.0)
                .gap(10.0)
                .items_center()
                .fill(t.rail)
                .child(brand);
            match t.skin {
                Skin::Valorant => bar
                    .border_sides([0.0, 0.0, 1.0, 0.0], t.edge)
                    .child(el().grow(1.0))
                    .children(links)
                    .child(el().grow(1.0))
                    .child(add),
                Skin::TwoXko => bar
                    .border_sides([0.0, 0.0, 3.0, 0.0], t.accent)
                    .children(links)
                    .child(el().grow(1.0))
                    .child(add),
                _ => bar
                    .border_sides([2.0, 0.0, 1.0, 0.0], t.edge)
                    .child(add)
                    .children(links),
            }
        }
    }
}
fn card_art_size(t: &Theme) -> (f32, f32) {
    let (width, height) = match t.skin {
        Skin::Valorant => (190.0, 218.0),
        Skin::Tft => (226.0, 150.0),
        Skin::TwoXko => (287.0, 128.0),
        _ => (254.0, 106.0),
    };
    (
        width + (t.scale - 1.0) * 106.0,
        height + (t.scale - 1.0) * 24.0,
    )
}

fn card_art(image: Option<&Image>, name: &str, pbe: bool, t: &Theme) -> El {
    let channel = if pbe { "pbe" } else { "live" };
    let channel_color = if pbe && t.skin == Skin::League && !t.light {
        color("#92d6db")
    } else {
        t.accent
    };
    let art = el()
        .w_full()
        .clip_rounded(t.radius())
        .gradient(t.rail, t.panel)
        .children(image.map(|image| {
            picture(image, SurfaceFit::Fill).pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        }));
    let name = text(name).font(t.title(18.0)).truncate();
    let badge = t.label(channel, 12.0, channel_color);
    match t.skin {
        Skin::Tft => art.child(
            row()
                .pin(Some(8.0), None, Some(8.0), Some(8.0))
                .items_center()
                .padding(8.0)
                .gap(8.0)
                .radius(8.0)
                .fill(t.rail)
                .border(1.0, t.accent)
                .child(name.color(t.foreground).grow(1.0).min_w(0.0))
                .child(badge),
        ),
        Skin::Valorant => art
            .child(
                el().pin(Some(0.0), Some(0.0), None, Some(0.0))
                    .w(3.0)
                    .fill(t.accent),
            )
            .child(
                col()
                    .pin(Some(3.0), None, Some(0.0), Some(0.0))
                    .padding(8.0)
                    .gap(2.0)
                    .fill(t.rail)
                    .border_sides([1.0, 0.0, 0.0, 0.0], t.accent)
                    .child(badge)
                    .child(name.color(t.foreground)),
            ),
        Skin::TwoXko => art
            .child(
                el().pin(None, Some(-22.0), Some(27.0), Some(-12.0))
                    .w(8.0)
                    .rotate(0.30)
                    .fill(t.accent.alpha(0.78)),
            )
            .child(
                row()
                    .pin(Some(0.0), None, Some(24.0), Some(0.0))
                    .padding(8.0)
                    .gap(7.0)
                    .items_center()
                    .fill(t.background)
                    .border_sides([3.0, 0.0, 0.0, 0.0], t.accent)
                    .child(name.color(t.foreground).grow(1.0).min_w(0.0))
                    .child(badge),
            ),
        _ => art
            .child(
                el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .gradient(Color::TRANSPARENT, Color::BLACK.alpha(0.86)),
            )
            .child(
                name.pin(Some(10.0), None, Some(10.0), Some(8.0))
                    .color(Color::WHITE),
            )
            .child(
                el().absolute(10.0, 10.0)
                    .padding(5.0)
                    .fill(t.background)
                    .border(1.0, channel_color.alpha(0.65))
                    .child(badge),
            ),
    }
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
                .ready_wallpaper(&profile.custom_background_image)
                .or_else(|| s.assets.as_ref().map(|assets| &assets.default_background));
            let footer_height = 52.0 + (t.scale - 1.0) * 24.0;
            let (card_width, art_height) = card_art_size(t);
            let launch_width = 86.0 + (t.scale - 1.0) * 48.0;
            let directory = profile.directory_name.clone();
            let mut card = col()
                .key(format!("profile-{}", profile.directory_name))
                .size(card_width, art_height + footer_height)
                .fill(t.panel)
                .clip_rounded(t.radius())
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
                .press_on_return()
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
            let ink = primary_ink(t);
            let play = image.map_or_else(
                || t.raw(if active { "■" } else { "▷" }, 15.0, ink),
                |icon| {
                    picture(icon, SurfaceFit::Fit)
                        .pixels_tint(ink)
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
                    t.label(if active { "stop" } else { "play" }, 14.0, ink)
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
                    .press_on_return()
                    .child(t.label("edit", 15.0, t.foreground))
                    .on_press_tx(move |s: &mut Desktop, tx| {
                        s.edit(Some(index));
                        if s.page == Page::Editor && tx.focus_visible() {
                            tx.focus("account-name", true);
                        }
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

fn choice(title: &str, selected: bool, t: &Theme) -> El {
    styled_choice(title, selected, t).checked(selected)
}

fn radio_choice(title: &str, selected: bool, t: &Theme) -> El {
    styled_choice(title, selected, t)
        .role("radio")
        .focus_selected(selected)
}

fn styled_choice(title: &str, selected: bool, t: &Theme) -> El {
    button(title, title, t)
        .press_on_return()
        .child(t.label(title, 15.0, t.foreground).shrink().wrap())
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
        name
    }
}

fn background_preview(s: &Desktop, name: &str, t: &Theme) -> El {
    let background = s.editor.profile.custom_background_image.as_str();
    let saved = s.ready_wallpaper(background);
    let default = s.assets.as_ref().map(|assets| &assets.default_background);
    let audition = s
        .editor
        .artwork_audition
        .filter(|path| *path != background || s.editor.upload.is_some())
        .and_then(|path| s.ready_thumbnail(path).map(|image| (path, image)));
    let (image, title) = if let Some((path, image)) = audition {
        (Some(image), preset_title(path, t))
    } else if let Some(upload) = &s.editor.upload {
        (Some(&upload.preview), t.tr("uploaded-image"))
    } else if assets::Gallery::for_preset(background).is_some() {
        let image = s
            .editor
            .preset_preview
            .as_ref()
            .and_then(|artwork| artwork.drawable())
            .or(saved)
            .or_else(|| s.ready_thumbnail(background));
        (image, preset_title(background, t))
    } else if let Some(image) = saved {
        (Some(image), t.tr("uploaded-image"))
    } else {
        (default, t.tr("default-image"))
    };
    let (width, height) = card_art_size(t);
    let pbe = s
        .editor
        .profile
        .is_pbe(s.config("UsePbe").as_bool().unwrap_or(false));
    let heading = text(t.tr("card-preview"))
        .font(t.title(17.0))
        .color(t.accent);
    let caption_title = t.raw(title.as_ref(), 14.0, t.foreground).wrap();
    let caption = if t.scale >= 1.5 {
        col()
            .w_full()
            .gap(2.0)
            .child(heading.w_full().wrap())
            .child(caption_title.w_full())
    } else {
        row()
            .w_full()
            .gap(6.0)
            .items_center()
            .child(heading.shrink().wrap())
            .child(caption_title.grow(1.0).min_w(96.0 * t.scale))
    };
    col().w_full().gap(6.0).child(caption).child(
        card_art(image, name, pbe, t)
            .key("background-preview")
            .max_w(width - 2.0)
            .aspect_ratio((width - 2.0) / height)
            .self_center()
            .role("button")
            .label(t.tr("choose-an-account-background"))
            .description(title)
            .focusable(true)
            .press_on_return()
            .cursor(rune::Cursor::Pointer)
            .on_press_tx(|s: &mut Desktop, tx| {
                let selected = if s.editor.upload.is_none() {
                    assets::Gallery::find_preset(&s.editor.profile.custom_background_image)
                } else {
                    None
                };
                let target = selected.or_else(|| {
                    let gallery = s.editor.gallery;
                    gallery.presets().next().map(|path| (gallery, path))
                });
                if let Some((gallery, path)) = target {
                    s.show_gallery(gallery);
                    tx.focus(path, true);
                    tx.scroll_into_view_in("background-gallery", path);
                }
            }),
    )
}

fn artwork_grid(columns: usize, tiles: impl IntoIterator<Item = (&'static str, El)>) -> El {
    let (keys, elements): (Vec<_>, Vec<_>) = tiles.into_iter().unzip();
    col()
        .key("artwork-grid")
        .focus_group()
        .w_full()
        .equal_columns(columns)
        .gap(8.0)
        .on_focus_within_change(|s: &mut Desktop, inside, _| {
            if !inside {
                s.editor.artwork_audition = None;
            }
        })
        .on_key(move |_: &mut Desktop, event, tx| {
            let Some(index) = keys.iter().position(|&key| Some(key) == tx.focused()) else {
                return false;
            };
            let column = index % columns;
            let next = match event.key {
                Key::Left => (column > 0).then(|| index - 1),
                Key::Right => (column + 1 < columns).then_some(index + 1),
                Key::Up => index.checked_sub(columns),
                Key::Down if index - column + columns < keys.len() => {
                    Some((index + columns).min(keys.len() - 1))
                }
                Key::Down => None,
                Key::Home => Some(0),
                Key::End => keys.len().checked_sub(1),
                _ => return false,
            };
            if let Some(&key) = next.and_then(|index| keys.get(index)) {
                tx.focus(key, true);
                tx.scroll_into_view_in("background-gallery", key);
            } else {
                tx.live_only();
            }
            true
        })
        .children(elements)
}

fn artwork_tile(
    path: &'static str,
    title: Cow<'static, str>,
    image: Option<&Image>,
    selected: bool,
    t: &Theme,
) -> (&'static str, El) {
    let mut tile = image
        .map_or_else(el, |image| picture(image, SurfaceFit::Fit))
        .fill(t.rail)
        .w_full()
        .aspect_ratio(16.0 / 9.0)
        .clip_rounded(0.0)
        .on_visible(move |s: &mut Desktop, visible, tx| {
            if !visible
                || s.request_thumbnail(path)
                    .and_then(|artwork| artwork.drawable())
                    .is_none()
            {
                tx.live_only();
            }
        });
    if selected {
        tile = tile.child(
            el().absolute(4.0, 4.0)
                .padding(3.0)
                .fill(t.background)
                .child(t.raw("✓", 14.0, t.accent)),
        );
    }
    let tile = labeled_button(path, title.as_ref(), t)
        .focus_selected(selected)
        .checked(selected)
        .on_press_tx(move |s: &mut Desktop, tx| {
            if !s.select_background(path) {
                tx.live_only();
            }
        })
        .on_key(move |s: &mut Desktop, event, tx| {
            if event.key == Key::Enter || matches!(&event.key, Key::Text(text) if text == " ") {
                if tx.key_repeat() || !s.select_background(path) {
                    tx.live_only();
                }
                true
            } else {
                false
            }
        })
        .on_focus_change(move |s: &mut Desktop, focused, _| {
            if focused {
                let _ = s.request_thumbnail(path);
                s.editor.artwork_audition = (s.editor.upload.is_some()
                    || s.editor.profile.custom_background_image != path)
                    .then_some(path);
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
                .child(t.raw(title, 13.0, t.foreground).wrap()),
        );
    (path, tile)
}

fn gallery_tabs(group: assets::Gallery, large_text: bool, t: &Theme) -> El {
    row()
        .w_full()
        .gap(8.0)
        .flex_wrap()
        .focus_group()
        .role("tablist")
        .orientation(rune::Orientation::Horizontal)
        .label(t.tr("card-backgrounds"))
        .on_key(move |_: &mut Desktop, event, tx| {
            // Rune's default tab arrow action activates as it moves focus.
            let tabs = assets::Gallery::ALL;
            let Some(index) = tabs
                .iter()
                .position(|tab| Some(tab.message()) == tx.focused())
            else {
                return false;
            };
            let next = match event.key {
                Key::Left => (index + tabs.len() - 1) % tabs.len(),
                Key::Right => (index + 1) % tabs.len(),
                Key::Up | Key::Down => {
                    tx.live_only();
                    return true;
                }
                Key::Home => 0,
                Key::End => tabs.len() - 1,
                _ => return false,
            };
            if next == index {
                tx.live_only();
                return true;
            }
            let key = tabs[next].message();
            tx.focus(key, true);
            if large_text {
                tx.scroll_into_view_in("background-gallery", key);
            }
            true
        })
        .children(assets::Gallery::ALL.map(|tab| {
            let selected = tab == group;
            let item = styled_choice(tab.message(), selected, t)
                .role("tab")
                .focus_selected(selected);
            let item = if selected {
                item.controls("artwork-grid")
            } else {
                item
            };
            item.on_press_tx(move |s: &mut Desktop, tx| {
                if !s.show_gallery(tab) {
                    tx.live_only();
                } else if large_text {
                    tx.scroll_into_view_in("background-gallery", tab.message());
                } else {
                    tx.scroll_to_instant("background-gallery", 0.0, 0.0);
                }
            })
        }))
}

fn background_gallery(s: &Desktop, t: &Theme) -> El {
    let group = s.editor.gallery;
    let background = s.editor.profile.custom_background_image.as_str();
    let default_selected = s.editor.upload.is_none() && background.is_empty();
    let dialog_title = t.tr("choose-an-account-background").into_owned();
    let image_filter = t.tr("images");
    let large_text = t.scale >= 1.5;
    let tabs = gallery_tabs(group, large_text, t);
    // Mount focusable tiles immediately; their art is requested as they enter the viewport.
    let columns = if t.scale > 1.5 {
        2
    } else if t.scale > 1.0 {
        3
    } else {
        4
    };
    let pictures = artwork_grid(
        columns,
        group.presets().map(|path| {
            artwork_tile(
                path,
                preset_title(path, t),
                s.ready_thumbnail(path),
                s.editor.upload.is_none() && background == path,
                t,
            )
        }),
    )
    .role("tabpanel")
    .label(t.tr(group.message()));
    let panel = t.panel(
        col()
            .key("gallery-panel")
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .padding(12.0)
            .gap(8.0),
    );
    let heading = text(t.tr("card-backgrounds"))
        .font(t.title(19.0))
        .color(t.accent);
    let controls = row().w_full().items_center().gap(8.0).flex_wrap();
    let controls = if large_text {
        controls.child(heading.w_full().wrap())
    } else {
        controls.child(heading).child(el().grow(1.0))
    };
    let default =
        choice("default-image", default_selected, t).on_press_tx(|s: &mut Desktop, tx| {
            if !s.select_background("") {
                tx.live_only();
            }
        });
    let upload = button("upload-background", "upload-image", t)
        .press_on_return()
        .child(t.label("upload-image", 15.0, t.foreground).shrink().wrap())
        .on_press_tx(move |_: &mut Desktop, tx| {
            tx.open_file(
                FileDialogOptions {
                    title: dialog_title.clone(),
                    ..Default::default()
                }
                .filter(image_filter.clone(), &["png", "jpg", "jpeg", "webp", "svg"]),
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
        });
    let controls = if large_text {
        let min_height = 36.0 + (t.scale - 1.0) * 16.0;
        controls
            .child(default.w_full().h_fit().min_h(min_height))
            .child(upload.w_full().h_fit().min_h(min_height))
    } else {
        controls.child(default).child(upload)
    };
    let scroll = col()
        .key("background-gallery")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default());
    if large_text {
        // At large text sizes the controls may wrap to several rows.
        panel.child(scroll.gap(8.0).child(controls).child(tabs).child(pictures))
    } else {
        panel
            .child(controls)
            .child(tabs)
            .child(scroll.child(pictures))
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
    let current = s
        .editor
        .profile
        .is_pbe(s.config("UsePbe").as_bool().unwrap_or(false));
    let channels = row()
        .role("radiogroup")
        .label(t.tr("launch-channel"))
        .focus_group()
        .gap(8.0)
        .flex_wrap()
        .children([("live", false), ("pbe", true)].map(|(title, value)| {
            radio_choice(title, current == value, t).on_press_tx(move |s: &mut Desktop, tx| {
                if s.editor.profile.use_pbe == Some(value) {
                    tx.live_only();
                } else {
                    s.editor.profile.use_pbe = Some(value);
                    s.play(Cue::Toggle);
                }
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
            t.panel(
                col()
                    .key("editor-sidebar")
                    .w(310.0 + (t.scale - 1.0) * 40.0)
                    .min_h(0.0)
                    .padding(10.0)
                    .gap(8.0)
                    .scroll(ScrollSpec::default())
                    .child(background_preview(s, preview_name, t))
                    .child(details),
            ),
        )
        .child(background_gallery(s, t));
    col()
        .key("editor-page")
        .on_key_preview(|s: &mut Desktop, event, tx| {
            event.key == Key::Escape && s.dismiss_with_focus(tx)
        })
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
                        .press_on_return()
                        .child(t.label("cancel", 15.0, t.foreground))
                        .on_press_tx(|s: &mut Desktop, tx| {
                            s.dismiss_with_focus(tx);
                        }),
                )
                .child(
                    primary("save-account", "save-account", t)
                        .press_on_return()
                        .child(t.label("save-account", 15.0, primary_ink(t)))
                        .on_press_tx(|s: &mut Desktop, tx| {
                            s.save_editor();
                            if s.page == Page::Accounts {
                                s.restore_focus_after_edit(tx);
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
    const ERROR_KEY: &str = "backup-password-error";
    let describe_error = |field: El| {
        if prompt.validation_error.is_some() {
            field.described_by(ERROR_KEY)
        } else {
            field
        }
    };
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
        .child(describe_error(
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
        ));
    if matches!(prompt.action, BackupAction::Export) {
        panel = panel.child(describe_error(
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
        ));
    }
    if let Some(error) = prompt.validation_error {
        panel = panel.child(
            t.label(error, 15.0, t.accent)
                .key(ERROR_KEY)
                .wrap()
                .role("alert"),
        );
    }
    let confirm = if matches!(prompt.action, BackupAction::Export) {
        "export"
    } else {
        "restore"
    };
    panel = panel.child(
        row()
            .key("backup-actions")
            .gap(8.0)
            .justify_end()
            .child(
                action("cancel", t, |s| {
                    s.dismiss();
                })
                .press_on_return(),
            )
            .child(action(confirm, t, Desktop::confirm_backup).press_on_return()),
    );
    Some(
        el().key("backup-scrim")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(Color::BLACK.alpha(0.66))
            .center()
            .child(panel),
    )
}

fn accounts_backdrop(s: &Desktop, t: &Theme) -> Option<El> {
    if s.page != Page::Accounts {
        return None;
    }
    let backdrop = el()
        .key("accounts-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .clip_rounded(0.0);
    let faint = t.accent.alpha(if t.light { 0.075 } else { 0.12 });
    Some(match t.skin {
        Skin::League if !t.light => backdrop.child(
            el().pin(None, Some(0.0), Some(0.0), Some(0.0))
                .w(880.0)
                .child(
                    picture(&s.assets.as_ref()?.default_background, SurfaceFit::Fill)
                        .w_full()
                        .h_full()
                        .opacity(0.48),
                )
                .child(el().w_full().h_full().absolute(0.0, 0.0).linear_gradient(
                    std::f32::consts::FRAC_PI_2,
                    [(0.0, t.background), (0.85, t.background.alpha(0.08))],
                ))
                .child(
                    el().w_full()
                        .h_full()
                        .absolute(0.0, 0.0)
                        .gradient(t.background.alpha(0.02), t.background.alpha(0.87)),
                ),
        ),
        Skin::Valorant => backdrop.linear_gradient(
            0.8,
            [
                (0.0, Color::TRANSPARENT),
                (0.54, Color::TRANSPARENT),
                (0.55, t.edge.alpha(0.12)),
                (0.81, faint),
                (0.82, Color::TRANSPARENT),
            ],
        ),
        Skin::Tft => backdrop
            .radial_gradient(
                [0.84, 0.23],
                [740.0, 440.0],
                [(0.0, t.accent.alpha(0.2)), (1.0, Color::TRANSPARENT)],
            )
            .child(
                el().pin(None, Some(125.0), Some(148.0), None)
                    .size(170.0, 170.0)
                    .radius(18.0)
                    .border(1.0, faint)
                    .rotate(std::f32::consts::FRAC_PI_4),
            ),
        Skin::TwoXko => backdrop.children([44.0, 108.0].map(|right| {
            el().pin(None, Some(-80.0), Some(right), None)
                .size(43.0, 790.0)
                .fill(faint)
                .rotate(0.36)
        })),
        _ => return None,
    })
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
        .on_window_focus(|s: &mut Desktop, focused, _| {
            if !focused {
                s.editor.artwork_audition = None;
            }
        })
        .on_layout_tx(|s: &mut Desktop, [_, _, w, h], tx| {
            let size = (w.round(), h.round());
            if s.dimensions != Some(size) {
                s.dimensions = Some(size);
                s.save_geometry_at = Some(tx.clock() + 0.5);
                tx.request_poll();
            }
        });
    root = root.children(accounts_backdrop(s, &t));
    if let Some(a) = s
        .assets
        .as_ref()
        .filter(|_| t.skin == Skin::League && !t.light)
    {
        root = root.child(
            picture(&a.pattern, SurfaceFit::Fill)
                .key("desktop-pattern")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .opacity(0.25),
        );
    }
    let shell = if t.skin == Skin::Tft { row() } else { col() };
    root = root.child(
        shell
            .key("desktop-shell")
            .w_full()
            .h_full()
            .child(navigation(s, &t))
            // Keep the Settings focus path stable when the navigation changes sides.
            .child(
                col()
                    .key("desktop-body")
                    .grow(1.0)
                    .min_w(0.0)
                    .min_h(0.0)
                    .child(content)
                    .child(footer),
            ),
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
