use rune::{Image, ImageCache, Waker};
use std::{
    borrow::Cow,
    fs,
    io::{self, Read},
    path::Path,
    sync::Arc,
};

use crate::store::Store;

macro_rules! asset {
    ($name:expr) => {
        const { $crate::assets::checked(include_bytes!(concat!("../assets/", $name))) }
    };
}
pub(crate) use asset;

pub const fn checked<const N: usize>(bytes: &'static [u8; N]) -> &'static [u8; N] {
    let prefix = b"version https://git-lfs.github.com/spec/v1";
    if N >= prefix.len() {
        let mut index = 0;
        while index < prefix.len() && bytes[index] == prefix[index] {
            index += 1;
        }
        assert!(
            index != prefix.len(),
            "Riot Switcher assets are missing. Run git lfs pull."
        );
    }
    bytes
}

pub const FONTS: &[&[u8]] = &[
    asset!("fonts/BeaufortforLoL-Bold.otf"),
    asset!("fonts/Spiegel-Regular.otf"),
    asset!("fonts/Spiegel-Bold.otf"),
    asset!("fonts/Raleway-Regular.ttf"),
    asset!("fonts/Raleway-Bold.ttf"),
];

macro_rules! presets {
    ($($name:literal),* $(,)?) => {
        &[$((
            concat!("preset/", $name),
            asset!(concat!("backgrounds/profiles_bg/", $name)) as &[u8],
        )),*]
    };
}

pub const PRESETS: &[(&str, &[u8])] = presets![
    // League of Legends
    "league-elementalist-lux.webp",
    "league-star-guardian-jinx.webp",
    "league-kda-akali.webp",
    "league-spirit-blossom-ahri.webp",
    "league-high-noon-lucian.webp",
    "league-project-vayne.webp",
    "league-nightbringer-yasuo.webp",
    "league-god-fist-lee-sin.webp",
    "league-dj-sona.webp",
    "league-pulsefire-ezreal.webp",
    "league-gun-goddess-miss-fortune.webp",
    "league-arcane-fractured-jinx.webp",
    "league-omega-squad-teemo.webp",
    "league-battle-queen-katarina.webp",
    "league-ashen-graveknight-mordekaiser.webp",
    "league-aatrox.webp",
    "league-ahri.webp",
    "league-ashe.webp",
    "league-aurelion-sol.webp",
    "league-bard.webp",
    "league-ekko.webp",
    "league-fiddlesticks.webp",
    "league-gwen.webp",
    "league-irelia.webp",
    "league-jhin.webp",
    "league-kayn.webp",
    "league-kindred.webp",
    "league-pantheon.webp",
    "league-riven.webp",
    "league-senna.webp",
    "league-thresh.webp",
    "league-yasuo.webp",
    // Classic League backgrounds
    "9.webp",
    "11.webp",
    "12.webp",
    "13.webp",
    "14.webp",
    "15.webp",
    "16.webp",
    "17.webp",
    "18.webp",
    "19.webp",
    "20.webp",
    // VALORANT
    "valorant-astra.webp",
    "valorant-breach.webp",
    "valorant-brimstone.webp",
    "valorant-chamber.webp",
    "valorant-clove.webp",
    "valorant-cypher.webp",
    "valorant-deadlock.webp",
    "valorant-fade.webp",
    "valorant-gekko.webp",
    "valorant-harbor.webp",
    "valorant-hush.webp",
    "valorant-iso.webp",
    "valorant-jett.webp",
    "valorant-kay-o.webp",
    "valorant-killjoy.webp",
    "valorant-miks.webp",
    "valorant-neon.webp",
    "valorant-omen.webp",
    "valorant-phoenix.webp",
    "valorant-raze.webp",
    "valorant-reyna.webp",
    "valorant-sage.webp",
    "valorant-skye.webp",
    "valorant-sova.webp",
    "valorant-tejo.webp",
    "valorant-veto.webp",
    "valorant-viper.webp",
    "valorant-vyse.webp",
    "valorant-waylay.webp",
    "valorant-yoru.webp",
    "valorant-episode-8-act-i.webp",
    // Teamfight Tactics: newest sets first, then event and tactician art
    "tft-prismatic-tour.webp",
    "tft-enchanted-wilds.webp",
    "tft-space-gods.webp",
    "tft-lore-and-legends.webp",
    "tft-ko-coliseum.webp",
    "tft-cyber-city.webp",
    "tft-into-the-arcane.webp",
    "tft-magic-n-mayhem.webp",
    "tft-inkborn-fables.webp",
    "tft-remix-rumble.webp",
    "tft-horizonbound.webp",
    "tft-runeterra-reforged.webp",
    "tft-glitched-out.webp",
    "tft-monsters-attack.webp",
    "tft-uncharted-realms.webp",
    "tft-dragonlands.webp",
    "tft-neon-nights.webp",
    "tft-gizmos-and-gadgets.webp",
    "tft-dawn-of-heroes.webp",
    "tft-reckoning.webp",
    "tft-festival-of-beasts.webp",
    "tft-fates.webp",
    "tft-return-to-the-stars.webp",
    "tft-galaxies.webp",
    "tft-rise-of-the-elements.webp",
    "tft-beta-set.webp",
    "tft-pengus-party.webp",
    "tft-chibi-forecast-janna.webp",
    "tft-chibi-majestic-empress-morgana.webp",
    // 2XKO
    "2xko-ahri.webp",
    "2xko-darius.webp",
    "2xko-duo-ekko-ahri.webp",
    "2xko-duo-yasuo-darius.webp",
    "2xko-ekko.webp",
    "2xko-illaoi-yasuo.webp",
    "2xko-illaoi.webp",
    "2xko-yasuo.webp",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Gallery {
    #[default]
    League,
    Valorant,
    Tft,
    TwoXko,
}

impl Gallery {
    pub(crate) const ALL: [Self; 4] = [Self::League, Self::Valorant, Self::Tft, Self::TwoXko];

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::League => "league-of-legends",
            Self::Valorant => "valorant",
            Self::Tft => "teamfight-tactics",
            Self::TwoXko => "game-2xko",
        }
    }

    pub(crate) fn presets(self) -> impl Iterator<Item = &'static str> {
        PRESETS
            .iter()
            .map(|&(path, _)| path)
            .filter(move |path| Self::classify_preset(path) == Some(self))
    }

    pub(crate) fn find_preset(path: &str) -> Option<(Self, &'static str)> {
        let (preset, _) = preset_asset(path)?;
        Some((Self::classify_preset(preset)?, preset))
    }

    fn classify_preset(path: &str) -> Option<Self> {
        let name = path.strip_prefix("preset/")?.strip_suffix(".webp")?;
        match name.split('-').next()? {
            "valorant" => Some(Self::Valorant),
            "tft" => Some(Self::Tft),
            "2xko" => Some(Self::TwoXko),
            "league" => Some(Self::League),
            _ if !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit()) => {
                Some(Self::League)
            }
            _ => None,
        }
    }
}

fn preset_asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    PRESETS.iter().copied().find(|&(preset, _)| preset == path)
}

pub(crate) fn preset_title(path: &str) -> Cow<'static, str> {
    let name = path.trim_start_matches("preset/").trim_end_matches(".webp");
    let (_, name) = name.split_once('-').unwrap_or(("", name));
    match name {
        "episode-8-act-i" => "Episode 8: Act I".into(),
        "kay-o" => "KAY/O".into(),
        "kda-akali" => "K/DA Akali".into(),
        "project-vayne" => "PROJECT: Vayne".into(),
        "dj-sona" => "DJ Sona".into(),
        "duo-ekko-ahri" => "Ekko & Ahri".into(),
        "duo-yasuo-darius" => "Yasuo & Darius".into(),
        "illaoi-yasuo" => "Illaoi & Yasuo".into(),
        "glitched-out" => "Glitched Out!".into(),
        "gizmos-and-gadgets" => "Gizmos & Gadgets".into(),
        "into-the-arcane" => "Into the Arcane".into(),
        "lore-and-legends" => "Lore & Legends".into(),
        "monsters-attack" => "Monsters Attack!".into(),
        "pengus-party" => "Pengu’s Party".into(),
        "return-to-the-stars" => "Return to the Stars".into(),
        "festival-of-beasts" => "Festival of Beasts".into(),
        "rise-of-the-elements" => "Rise of the Elements".into(),
        "dawn-of-heroes" => "Dawn of Heroes".into(),
        "ko-coliseum" => "K.O. Coliseum".into(),
        "magic-n-mayhem" => "Magic n’ Mayhem".into(),
        _ => {
            let mut title = String::with_capacity(name.len());
            for (index, word) in name.split('-').enumerate() {
                if index != 0 {
                    title.push(' ');
                }
                let mut letters = word.chars();
                if let Some(first) = letters.next() {
                    title.push(first.to_ascii_uppercase());
                    title.push_str(letters.as_str());
                }
            }
            Cow::Owned(title)
        }
    }
}

#[cfg(test)]
#[test]
fn all_presets_are_unique_and_browsable_in_four_galleries() {
    let mut paths = std::collections::HashSet::new();
    let mut counts = [0; Gallery::ALL.len()];
    for (path, _) in PRESETS {
        assert!(paths.insert(*path), "duplicate preset: {path}");
        let (gallery, _) =
            Gallery::find_preset(path).expect("every shipped preset belongs to a gallery");
        let index = Gallery::ALL
            .iter()
            .position(|&item| item == gallery)
            .unwrap();
        counts[index] += 1;
    }
    assert!(counts.iter().all(|count| *count > 0));
    for path in ["preset/9.webp", "preset/league-ekko.webp"] {
        assert_eq!(Gallery::find_preset(path), Some((Gallery::League, path)));
    }
    assert_eq!(Gallery::find_preset("preset/tft-unshipped.webp"), None);
}

#[cfg(test)]
#[test]
fn every_gallery_thumbnail_decodes_with_the_desktop_image_cache() -> Result<(), String> {
    let assets = Assets::new(Arc::new(|| {}));
    for gallery in Gallery::ALL {
        let thumbnails: Vec<_> = gallery
            .presets()
            .map(|path| (path, assets.thumbnail(gallery, path)))
            .collect();
        for (path, thumbnail) in thumbnails {
            thumbnail
                .ok_or_else(|| format!("missing gallery thumbnail: {path}"))?
                .wait()
                .map_err(|error| format!("could not decode {path}: {error}"))?;
        }
    }
    Ok(())
}

pub(crate) fn read_artwork(path: &Path) -> io::Result<(Vec<u8>, String)> {
    let extension = path
        .extension()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp" | "svg") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose a PNG, JPEG, WebP or SVG image.",
        ));
    }
    const MAX_IMAGE: u64 = 16 * 1024 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_IMAGE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_IMAGE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose an image smaller than 16 MiB.",
        ));
    }
    Ok((bytes, extension))
}

/// Rune headless flags; these must never touch the real store or wait on wall-clock image timing.
pub(crate) fn headless_requested() -> bool {
    std::env::args_os().any(|arg| {
        ["--snap", "--tree", "--script"]
            .iter()
            .any(|flag| arg == *flag)
    })
}

pub struct Assets {
    pub cache: Arc<ImageCache>,
    pub headless: bool,
    pub default_background: Image,
    pub pattern: Image,
    pub logo: Image,
    pub play: Image,
    pub stop: Image,
}

impl Assets {
    pub fn new(waker: Waker) -> Self {
        let cache = Arc::new(ImageCache::new(waker));
        // Rune runs headless frames on a virtual clock, while image workers use wall time.
        let headless = headless_requested();
        let assets = Self {
            // The 880-DIP backdrop and the cards share one decoded image.
            default_background: cache.load_scaled(
                &asset!("backgrounds/profiles_bg/20.webp")[..],
                880.0,
                1.5,
            ),
            pattern: cache.load(&asset!("icons/hextech/hextech-lines-bg.png")[..]),
            logo: cache.load_scaled(&asset!("icon_nobg.png")[..], 36.0, 3.0),
            play: cache.load(&asset!("icons/ui/icon_play.png")[..]),
            stop: cache.load(&asset!("icons/ui/icon_stop.png")[..]),
            cache,
            headless,
        };
        for image in [
            &assets.default_background,
            &assets.pattern,
            &assets.logo,
            &assets.play,
            &assets.stop,
        ] {
            assets.wait_for_fixture(image);
        }
        assets
    }

    pub fn preset_background(&self, location: &str) -> Option<Image> {
        let (_, bytes) = preset_asset(location)?;
        let image = self.cache.load_scaled(bytes, 420.0, 2.0);
        self.wait_for_fixture(&image);
        Some(image)
    }

    pub fn local_background(cache: &ImageCache, root: &Path, location: &str) -> Option<Image> {
        let path = Store::local_background_at(root, location).ok()??;
        // Same bound as uploads: a restored backup must not be able to make
        // the accounts screen read an unbounded file into memory.
        const MAX_IMAGE: u64 = 16 * 1024 * 1024;
        let mut bytes = Vec::new();
        fs::File::open(path)
            .ok()?
            .take(MAX_IMAGE + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_IMAGE {
            return None;
        }
        Some(cache.load_scaled(bytes, 420.0, 2.0))
    }

    pub fn thumbnail(&self, gallery: Gallery, location: &str) -> Option<Image> {
        if Gallery::classify_preset(location) != Some(gallery) {
            return None;
        }
        let (_, bytes) = preset_asset(location)?;
        let image = self.cache.load_scaled(bytes, 224.0, 1.5);
        self.wait_for_fixture(&image);
        Some(image)
    }

    fn wait_for_fixture(&self, image: &Image) {
        if self.headless {
            let _ = image.wait();
        }
    }

    pub fn decode_upload(&self, bytes: &[u8]) -> Result<Image, String> {
        let image = self.cache.load_scaled(bytes, 360.0, 1.5);
        image.wait().map_err(|error| error.to_string())?;
        Ok(image)
    }
}
