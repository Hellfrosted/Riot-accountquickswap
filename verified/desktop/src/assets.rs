use rune::{Image, ImageCache, Waker};
use std::fs;

use crate::store::Store;

macro_rules! asset {
    ($name:literal) => {
        const { $crate::assets::checked(include_bytes!(concat!("../../../assets/", $name))) }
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
            concat!("res://assets/backgrounds/profiles_bg/", $name),
            const { checked(include_bytes!(concat!("../../../assets/backgrounds/profiles_bg/", $name))) } as &[u8],
        )),*]
    };
}

pub const PRESETS: &[(&str, &[u8])] = presets![
    "1.webp", "2.webp", "3.webp", "4.webp", "5.webp", "6.webp", "7.webp", "8.webp", "9.webp",
    "10.webp", "11.webp", "12.webp", "13.webp", "14.webp", "15.webp", "16.webp", "17.webp",
    "18.webp", "19.webp", "20.webp", "21.svg", "22.svg", "23.svg", "24.svg", "25.webp", "26.webp",
    "27.webp", "28.webp", "29.webp", "30.webp", "31.webp", "32.webp", "33.webp", "34.webp",
    "35.webp", "36.webp", "37.webp", "38.webp", "39.webp", "40.webp",
];

pub struct Assets {
    cache: ImageCache,
    headless: bool,
    pub default_background: Image,
    pub pattern: Image,
    pub divider: Image,
    pub logo: Image,
    pub add: Image,
    pub home: Image,
    pub settings: Image,
    pub play: Image,
    pub stop: Image,
}

impl Assets {
    pub fn new(waker: Waker) -> Self {
        let cache = ImageCache::new(waker);
        // Rune runs headless frames on a virtual clock, while image workers use wall time.
        let headless = cfg!(debug_assertions)
            && std::env::args_os().any(|arg| {
                ["--snap", "--tree", "--script"]
                    .iter()
                    .any(|flag| arg == *flag)
            });
        let assets = Self {
            default_background: cache.load_scaled(
                &asset!("backgrounds/default_bg.webp")[..],
                420.0,
                2.0,
            ),
            pattern: cache.load(&asset!("icons/hextech/hextech-lines-bg.png")[..]),
            divider: cache.load(&asset!("icons/hextech/title_divider.png")[..]),
            logo: cache.load(&asset!("icon_nobg.png")[..]),
            add: cache.load(&asset!("icons/ui/icon_add.png")[..]),
            home: cache.load(&asset!("icons/ui/icon_home.png")[..]),
            settings: cache.load(&asset!("icons/ui/icon_settings.png")[..]),
            play: cache.load(&asset!("icons/ui/icon_play.png")[..]),
            stop: cache.load(&asset!("icons/ui/icon_stop.png")[..]),
            cache,
            headless,
        };
        for image in [
            &assets.default_background,
            &assets.pattern,
            &assets.divider,
            &assets.logo,
            &assets.add,
            &assets.home,
            &assets.settings,
            &assets.play,
            &assets.stop,
        ] {
            assets.wait_for_fixture(image);
        }
        assets
    }

    pub fn profile_background(&self, store: Option<&Store>, location: &str) -> Image {
        if let Some((_, bytes)) = PRESETS.iter().find(|(name, _)| *name == location) {
            let image = self.cache.load_scaled(*bytes, 420.0, 2.0);
            self.wait_for_fixture(&image);
            return image;
        }
        if let Some(path) = store.and_then(|store| store.local_background(location).ok().flatten())
            && let Ok(bytes) = fs::read(path)
        {
            let image = self.cache.load_scaled(bytes, 420.0, 2.0);
            self.wait_for_fixture(&image);
            return image;
        }
        self.default_background.clone()
    }

    pub fn thumbnails(&self) -> Vec<Image> {
        let images: Vec<_> = PRESETS
            .iter()
            .map(|(_, bytes)| self.cache.load_scaled(*bytes, 124.0, 1.5))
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
