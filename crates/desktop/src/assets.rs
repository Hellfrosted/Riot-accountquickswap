use rune::{Image, ImageCache, Waker};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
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
    // League of Legends
    "league-aatrox.webp",
    "league-ahri.webp",
    "league-bard.webp",
    "league-ekko.webp",
    "league-jhin.webp",
    "league-kayn.webp",
    "league-kindred.webp",
    "league-riven.webp",
    "league-senna.webp",
    "league-thresh.webp",
    // VALORANT
    "valorant-jett.webp",
    "valorant-deadlock.webp",
    "valorant-episode-8-act-i.webp",
    "valorant-gekko.webp",
    "valorant-harbor.webp",
    "valorant-iso.webp",
    "valorant-sage.webp",
    "valorant-skye.webp",
    "valorant-sova.webp",
    "valorant-viper.webp",
    // Teamfight Tactics
    "tft-chibi-forecast-janna.webp",
    "tft-enchanted-wilds.webp",
    "tft-chibi-majestic-empress-morgana.webp",
    "tft-into-the-arcane.webp",
    "tft-ko-coliseum.webp",
    "tft-lore-and-legends.webp",
    "tft-magic-n-mayhem.webp",
    "tft-pengus-party.webp",
    "tft-remix-rumble.webp",
    "tft-space-gods.webp",
    // League of Legends
    "league-ashe.webp",
    "league-aurelion-sol.webp",
    "league-fiddlesticks.webp",
    "league-gwen.webp",
    "league-irelia.webp",
    "league-pantheon.webp",
    "league-yasuo.webp",
    // VALORANT Agent Mastery
    "valorant-chamber.webp",
    "valorant-cypher.webp",
    "valorant-killjoy.webp",
    "valorant-neon.webp",
    "valorant-phoenix.webp",
    "valorant-reyna.webp",
    // Teamfight Tactics
    "tft-dragonlands.webp",
    "tft-gizmos-and-gadgets.webp",
    "tft-monsters-attack.webp",
    "tft-prismatic-tour.webp",
    "tft-reckoning.webp",
    "tft-runeterra-reforged.webp",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Gallery {
    #[default]
    League,
    Valorant,
    Tft,
    TwoXko,
    LeagueArchive,
}

impl Gallery {
    pub(crate) const ALL: [Self; 5] = [
        Self::League,
        Self::Valorant,
        Self::Tft,
        Self::TwoXko,
        Self::LeagueArchive,
    ];

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::League => "league-of-legends",
            Self::Valorant => "valorant",
            Self::Tft => "teamfight-tactics",
            Self::TwoXko => "game-2xko",
            Self::LeagueArchive => "league-archive",
        }
    }

    pub(crate) fn for_preset(path: &str) -> Option<Self> {
        let name = path.strip_prefix("preset/")?.strip_suffix(".webp")?;
        match name.split('-').next()? {
            "valorant" => Some(Self::Valorant),
            "tft" => Some(Self::Tft),
            "league" if name != "league-ekko" => Some(Self::League),
            _ => Some(Self::LeagueArchive),
        }
    }
}

pub(crate) fn preset_title(path: &str) -> String {
    let name = path.trim_start_matches("preset/").trim_end_matches(".webp");
    let (_, name) = name.split_once('-').unwrap_or(("", name));
    match name {
        "episode-8-act-i" => "Episode 8: Act I".into(),
        "ko-coliseum" => "K.O. Coliseum".into(),
        "magic-n-mayhem" => "Magic n’ Mayhem".into(),
        _ => name
            .split('-')
            .map(|word| {
                let mut letters = word.chars();
                letters.next().map_or_else(String::new, |first| {
                    format!(
                        "{}{rest}",
                        first.to_ascii_uppercase(),
                        rest = letters.as_str()
                    )
                })
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

#[cfg(test)]
#[test]
fn featured_galleries_are_balanced_and_all_presets_are_browsable() {
    let mut counts = [0; Gallery::ALL.len()];
    for (path, _) in PRESETS {
        let index = Gallery::ALL
            .iter()
            .position(|&gallery| Some(gallery) == Gallery::for_preset(path))
            .expect("every shipped preset belongs to a gallery");
        counts[index] += 1;
    }
    assert_eq!(&counts[..3], &[16; 3]);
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

pub(crate) struct Artwork {
    pub path: PathBuf,
    pub name: String,
    pub image: Image,
}

pub(crate) fn folder_artwork(cache: &ImageCache, folder: &Path) -> io::Result<Vec<Artwork>> {
    let mut files = fs::read_dir(folder)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    files.sort_unstable();
    Ok(files
        .into_iter()
        .filter_map(|path| {
            let name = path.file_stem()?.to_string_lossy().into_owned();
            let (bytes, _) = read_artwork(&path).ok()?;
            let image = cache.load_scaled(bytes, 224.0, 1.5);
            image.wait().ok()?;
            Some(Artwork { path, name, image })
        })
        .take(16)
        .collect())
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
        let headless = cfg!(debug_assertions)
            && std::env::args_os().any(|arg| {
                ["--snap", "--tree", "--script"]
                    .iter()
                    .any(|flag| arg == *flag)
            });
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
        let (_, bytes) = PRESETS.iter().find(|(name, _)| *name == location)?;
        let image = self.cache.load_scaled(*bytes, 420.0, 2.0);
        self.wait_for_fixture(&image);
        Some(image)
    }

    pub fn local_background(cache: &ImageCache, root: &Path, location: &str) -> Option<Image> {
        let path = Store::local_background_at(root, location).ok()??;
        let bytes = fs::read(path).ok()?;
        Some(cache.load_scaled(bytes, 420.0, 2.0))
    }

    pub fn thumbnails(&self) -> Vec<Image> {
        let images: Vec<_> = PRESETS
            .iter()
            .map(|(_, bytes)| self.cache.load_scaled(*bytes, 224.0, 1.5))
            .collect();
        for image in &images {
            self.wait_for_fixture(image);
        }
        images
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
