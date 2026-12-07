use crate::storage::contained_path;
use crate::{
    preferences::{source_profile, sync_enabled},
    session,
    store::{Profile, Store, read_json, write_json},
};
use riot_verified_core::video::{decimal_token, replace_value};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, ErrorKind, Read, Write},
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Snapshots older than this are refused at deploy time rather than silently
/// overwriting current settings with months-old values.
const MAX_SNAPSHOT_AGE_SECS: u64 = 90 * 24 * 60 * 60;

const MAX_INI_BYTES: u64 = 4 * 1024 * 1024;
const SCALABILITY: &str = "scalabilitygroups";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Tft,
    ValorantHost,
}

impl Target {
    const ALL: [Self; 2] = [Self::Tft, Self::ValorantHost];

    pub fn key(self) -> &'static str {
        match self {
            Self::Tft => "SyncTftSettings",
            Self::ValorantHost => "SyncValorantSettings",
        }
    }

    pub fn source_key(self) -> &'static str {
        match self {
            Self::Tft => "TftSettingsSourceDirectory",
            Self::ValorantHost => "ValorantSettingsSourceDirectory",
        }
    }

    fn section(self) -> &'static str {
        match self {
            Self::Tft => "/script/tftsettings.tftusersettings",
            Self::ValorantHost => "/script/shootergame.shootergameusersettings",
        }
    }

    fn file(self, root: &Path) -> io::Result<PathBuf> {
        let relative = match self {
            Self::Tft => "TFT/Saved/Config/WindowsClient/GameUserSettings.ini",
            Self::ValorantHost => "VALORANT/Saved/Config/WindowsClient/GameUserSettings.ini",
        };
        contained_path(root, relative, true)
    }

    fn snapshot(self, store: &Store, source: &Profile) -> io::Result<PathBuf> {
        let name = match self {
            Self::Tft => "tft-settings.json",
            Self::ValorantHost => "valorant-host-settings.json",
        };
        contained_path(
            &store.profile_directory(&source.directory_name)?,
            name,
            false,
        )
    }

    fn stopped(self, processes: &[(String, u32)]) -> bool {
        let names = match self {
            Self::Tft => ["TFTClient.exe", "TFTClient-Win64-Shipping.exe"],
            Self::ValorantHost => ["VALORANT.exe", "VALORANT-Win64-Shipping.exe"],
        };
        !processes
            .iter()
            .any(|(image, _)| names.iter().any(|name| image.eq_ignore_ascii_case(name)))
    }
}

#[derive(Clone, Copy)]
enum ValueKind {
    Bool,
    Size,
    Mode,
    Fps,
    Scale,
    Quality,
    TftAudio,
    TftGraphics,
}

impl ValueKind {
    fn parse(target: Target, section: &str, key: &str) -> Option<Self> {
        if section == SCALABILITY {
            return match key {
                "sg.resolutionquality" => Some(Self::Scale),
                "sg.viewdistancequality"
                | "sg.antialiasingquality"
                | "sg.shadowquality"
                | "sg.globalilluminationquality"
                | "sg.reflectionquality"
                | "sg.postprocessquality"
                | "sg.texturequality"
                | "sg.effectsquality"
                | "sg.foliagequality"
                | "sg.shadingquality"
                | "sg.landscapequality" => Some(Self::Quality),
                _ => None,
            };
        }
        match key {
            "busevsync" | "busedynamicresolution" => Some(Self::Bool),
            "audioqualitylevel" | "lastconfirmedaudioqualitylevel" => Some(Self::Quality),
            "audiosettings" if target == Target::Tft => Some(Self::TftAudio),
            "graphicssettings" if target == Target::Tft => Some(Self::TftGraphics),
            "resolutionsizex"
            | "resolutionsizey"
            | "lastuserconfirmedresolutionsizex"
            | "lastuserconfirmedresolutionsizey" => Some(Self::Size),
            "fullscreenmode" | "lastconfirmedfullscreenmode" | "preferredfullscreenmode" => {
                Some(Self::Mode)
            }
            "frameratelimit" => Some(Self::Fps),
            _ => None,
        }
    }

    fn accepts(self, value: &str) -> bool {
        let (min, max, dot) = match self {
            Self::Bool => {
                return value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false");
            }
            Self::Size => (1.0, 32768.0, false),
            Self::Mode => (0.0, 2.0, false),
            Self::Fps => (0.0, 10000.0, true),
            Self::Scale => (0.0, 100.0, true),
            Self::Quality => (0.0, 4.0, false),
            Self::TftAudio => return tft_audio(value),
            Self::TftGraphics => return tft_graphics(value),
        };
        numeric(value, min..=max, dot)
    }
}

fn numeric(value: &str, range: RangeInclusive<f64>, dot: bool) -> bool {
    decimal_token(value.as_bytes(), dot)
        && value
            .parse::<f64>()
            .is_ok_and(|number| range.contains(&number))
}

// TFT serializes its mixer as an Unreal tuple with two fixed channel lists.
// Reject unfamiliar fields rather than sharing an opaque settings blob.
fn tft_audio(value: &str) -> bool {
    fn volumes(mut input: &str) -> Option<&str> {
        let mut seen = 0u8;
        input = input.strip_prefix('(')?;
        loop {
            let (channel, rest) = input.strip_prefix('(')?.split_once(',')?;
            let (volume, rest) = rest.split_once(')')?;
            let bit = match channel {
                "Global" => 1,
                "Music" => 2,
                "SFX" => 4,
                "Voice" => 8,
                "Ambience" => 16,
                _ => return None,
            };
            let volume = volume.trim_matches(' ');
            if seen & bit != 0 || !numeric(volume, 0.0..=1.0, true) {
                return None;
            }
            seen |= bit;
            if let Some(rest) = rest.strip_prefix(')') {
                return (seen == 31).then_some(rest);
            }
            input = rest.strip_prefix(',')?;
        }
    }
    value
        .strip_prefix("(Volumes=")
        .and_then(volumes)
        .and_then(|rest| rest.strip_prefix(",InGameVolumes="))
        .and_then(volumes)
        .is_some_and(|rest| {
            matches!(
                rest,
                ")" | ",bPlayArenaMusicTrack=True)" | ",bPlayArenaMusicTrack=False)"
            )
        })
}

fn tft_graphics(value: &str) -> bool {
    let Some(fields) = value
        .strip_prefix('(')
        .and_then(|value| value.strip_suffix(')'))
    else {
        return false;
    };
    let mut seen = std::collections::BTreeSet::new();
    fields.split(',').all(|field| {
        let Some((key, value)) = field.split_once('=') else {
            return false;
        };
        let valid = match key {
            "bBatterySaverMode" | "bPerformanceMode" | "bDynamicShadowsEnabled" => {
                ValueKind::Bool.accepts(value)
            }
            "PreferredFrameRateLimit" => ValueKind::Fps.accepts(value),
            "QualitySettingPreset" | "AutomaticGraphicsMode" => ValueKind::Quality.accepts(value),
            "RenderResolutionScale" => ValueKind::Scale.accepts(value),
            "UIScale" => numeric(value, 0.1..=4.0, true),
            _ => false,
        };
        valid && seen.insert(key)
    }) && seen.len() == 8
}

struct Entry {
    kind: ValueKind,
    value: Range<usize>,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    target: Target,
    values: BTreeMap<String, String>,
    #[serde(default)]
    captured_at_unix: u64,
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn entries(target: Target, ini: &str) -> BTreeMap<String, Option<Entry>> {
    let mut result = BTreeMap::new();
    let mut offset = 0;
    let mut section = "";
    let mut seen_product = false;
    let mut seen_scalability = false;
    for line in ini.split_inclusive('\n') {
        let line_offset = offset;
        offset += line.len();
        let bom = if line_offset == 0 && line.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        let trimmed = line[bom..].trim();
        if trimmed.starts_with('[') {
            section = "";
            if let Some(name) = trimmed
                .strip_prefix('[')
                .and_then(|name| name.strip_suffix(']'))
            {
                let (seen, name) = if name.eq_ignore_ascii_case(target.section()) {
                    (&mut seen_product, target.section())
                } else if name.eq_ignore_ascii_case(SCALABILITY) {
                    (&mut seen_scalability, SCALABILITY)
                } else {
                    continue;
                };
                if *seen {
                    return BTreeMap::new();
                }
                *seen = true;
                section = name;
            }
            continue;
        }

        if section.is_empty() {
            continue;
        }
        let Some((key, tail)) = line[bom..].split_once('=') else {
            continue;
        };
        let key_trimmed = key.trim();
        let operator = key_trimmed.starts_with(['+', '-', '.', '!']);
        let name = if operator {
            key_trimmed[1..].trim()
        } else {
            key_trimmed
        }
        .to_ascii_lowercase();
        let Some(kind) = ValueKind::parse(target, section, &name) else {
            continue;
        };
        let value = tail.trim();
        let start = line_offset + bom + key.len() + 1 + (tail.len() - tail.trim_start().len());
        result
            .entry(format!("{section}:{name}"))
            .and_modify(|entry| *entry = None)
            .or_insert((!operator).then_some(Entry {
                kind,
                value: start..start + value.len(),
            }));
    }
    result
}

fn capture_text(target: Target, ini: &str) -> Snapshot {
    let values = entries(target, ini)
        .into_iter()
        .filter_map(|(key, entry)| {
            let entry = entry?;
            let value = &ini[entry.value];
            entry.kind.accepts(value).then(|| (key, value.to_owned()))
        })
        .collect();
    Snapshot {
        target,
        values,
        captured_at_unix: 0,
    }
}

fn merge_text(target: Target, ini: &str, snapshot: Snapshot) -> Option<String> {
    if target != snapshot.target {
        return None;
    }
    let mut updates: Vec<_> = entries(target, ini)
        .into_iter()
        .filter_map(|(key, entry)| {
            let entry = entry?;
            let value = snapshot.values.get(&key)?;
            let current = &ini[entry.value.clone()];
            (value != current && entry.kind.accepts(value) && entry.kind.accepts(current))
                .then_some((entry.value, value))
        })
        .collect();
    if updates.is_empty() {
        return None;
    }
    updates.sort_unstable_by_key(|(range, _)| range.start);
    let mut updated = ini.as_bytes().to_vec();
    for (range, value) in updates.into_iter().rev() {
        updated = replace_value(&updated, range.start, range.end, value.as_bytes())?;
    }
    String::from_utf8(updated).ok()
}

pub(crate) fn read_settings(path: &Path) -> io::Result<Option<String>> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut ini = String::new();
    match Read::by_ref(&mut file)
        .take(MAX_INI_BYTES + 1)
        .read_to_string(&mut ini)
    {
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::InvalidData => return Ok(None),
        Err(error) => return Err(error),
    }
    Ok((ini.len() as u64 <= MAX_INI_BYTES && !ini.contains('\0')).then_some(ini))
}

pub(crate) fn write_settings(
    path: &Path,
    updated: &str,
    can_publish: impl FnOnce() -> io::Result<bool>,
) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "Missing settings folder."))?;
    let mut stage = tempfile::NamedTempFile::new_in(parent)?;
    stage.write_all(updated.as_bytes())?;
    stage.as_file().sync_all()?;
    if can_publish()? {
        stage.persist(path).map_err(|error| error.error)?;
    }
    Ok(())
}

const TARGET_IMAGES: [&str; 4] = [
    "TFTClient.exe",
    "TFTClient-Win64-Shipping.exe",
    "VALORANT.exe",
    "VALORANT-Win64-Shipping.exe",
];

pub fn capture(store: &Store, local: &Path, previous: &Profile) -> io::Result<()> {
    let mut snapshot_of_processes = None;
    for target in Target::ALL.into_iter().filter(|target| {
        sync_enabled(store, target.key())
            && source_profile(store, target.source_key())
                .is_some_and(|source| source.directory_name == previous.directory_name)
    }) {
        let processes = snapshot_of_processes
            .get_or_insert_with(|| session::process_snapshot_matching(&TARGET_IMAGES));
        if !processes
            .as_ref()
            .is_ok_and(|processes| target.stopped(processes))
        {
            continue;
        }
        let Some(ini) = read_settings(&target.file(local)?)? else {
            continue;
        };
        let mut snapshot = capture_text(target, &ini);
        snapshot.captured_at_unix = now_unix();
        if !snapshot.values.is_empty() {
            write_json(&target.snapshot(store, previous)?, &snapshot)?;
        }
    }
    Ok(())
}

pub fn deploy(store: &Store, local: &Path) -> io::Result<()> {
    // One filtered snapshot shared by all targets (as capture already does)
    // instead of a full enumeration per target at publish time; taken lazily
    // on first publish so sync-disabled deploys pay nothing. The
    // settings-file re-read in the publish guard still catches a game
    // starting mid-deploy.
    let processes: std::cell::RefCell<Option<Vec<(String, u32)>>> = std::cell::RefCell::new(None);
    deploy_with(store, local, |target| {
        let mut slot = processes.borrow_mut();
        if slot.is_none() {
            *slot = session::process_snapshot_matching(&TARGET_IMAGES).ok();
        }
        slot.as_ref().is_some_and(|p| target.stopped(p))
    })
}

fn deploy_with(store: &Store, local: &Path, stopped: impl Fn(Target) -> bool) -> io::Result<()> {
    for target in Target::ALL
        .into_iter()
        .filter(|target| sync_enabled(store, target.key()))
    {
        let Some(source) = source_profile(store, target.source_key()) else {
            continue;
        };
        let path = target.file(local)?;
        let Some(original) = read_settings(&path)? else {
            continue;
        };
        let Some(snapshot): Option<Snapshot> = read_json(&target.snapshot(store, source)?)? else {
            continue;
        };
        if snapshot.captured_at_unix != 0
            && now_unix().saturating_sub(snapshot.captured_at_unix) > MAX_SNAPSHOT_AGE_SECS
        {
            continue;
        }
        let Some(updated) = merge_text(target, &original, snapshot) else {
            continue;
        };
        write_settings(&path, &updated, || {
            Ok(stopped(target)
                && read_settings(&target.file(local)?)?.as_deref() == Some(original.as_str()))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tft_syncs_mixer_and_ui_scale_without_copying_game_state() {
        let ini = |volume: &str, scale: &str, id: &str| {
            format!(
                concat!(
                    "\u{feff}[/Script/TFTSettings.TFTUserSettings]\r\n",
                    "AudioSettings=(Volumes=((Global, {}),(Music, 0.2),(SFX, 0.75),(Voice, 0.75),(Ambience, 0.75)),InGameVolumes=((Global, 0.5),(Music, 0.2),(SFX, 0.75),(Voice, 0.75),(Ambience, 0.75)),bPlayArenaMusicTrack=True)\r\n",
                    "GraphicsSettings=(bBatterySaverMode=False,bPerformanceMode=False,bDynamicShadowsEnabled=True,PreferredFrameRateLimit=120.000000,QualitySettingPreset=2,RenderResolutionScale=100,AutomaticGraphicsMode=1,UIScale={})\r\n",
                    "LastPlayedRankedGameId={}\r\n"
                ),
                volume, scale, id
            )
        };
        let source = ini("0.2", "1.2", "source-id");
        let destination = ini("0.8", "1.0", "destination-id");
        assert_eq!(
            merge_text(
                Target::Tft,
                &destination,
                capture_text(Target::Tft, &source)
            ),
            Some(ini("0.2", "1.2", "destination-id"))
        );
        let unknown = source
            .replace("Ambience", "AccountId")
            .replace("UIScale", "ClientId");
        assert!(
            merge_text(
                Target::Tft,
                &destination,
                capture_text(Target::Tft, &unknown)
            )
            .is_none()
        );
    }

    #[test]
    fn each_game_deploys_only_its_selected_profiles_snapshot() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path().join("store"))?;
        for name in ["First", "Second"] {
            let mut profile = Profile::empty();
            profile.profile_name = name.into();
            store.save_profile(None, profile)?;
        }
        let profiles = store.profiles().to_vec();
        let local = root.path();
        let tft = local.join("TFT/Saved/Config/WindowsClient/GameUserSettings.ini");
        let valorant = local.join("VALORANT/Saved/Config/WindowsClient/GameUserSettings.ini");
        let tft_source = "TftSettingsSourceDirectory";
        let valorant_source = "ValorantSettingsSourceDirectory";
        let ini = |section, level| format!("[{section}]\nAudioQualityLevel={level}\n");
        for (target, path, section, enabled, source, chosen) in [
            (
                Target::Tft,
                &tft,
                "/Script/TFTSettings.TFTUserSettings",
                "SyncTftSettings",
                tft_source,
                0,
            ),
            (
                Target::ValorantHost,
                &valorant,
                "/Script/ShooterGame.ShooterGameUserSettings",
                "SyncValorantSettings",
                valorant_source,
                1,
            ),
        ] {
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, ini(section, 0))?;
            for (index, profile) in profiles.iter().enumerate() {
                write_json(
                    &target.snapshot(&store, profile)?,
                    &capture_text(target, &ini(section, index + 1)),
                )?;
            }
            store.set_config(enabled, serde_json::json!(true))?;
            store.set_config(source, serde_json::json!(profiles[chosen].directory_name))?;
        }
        deploy_with(&store, local, |_| true)?;
        assert!(fs::read_to_string(&tft)?.contains("AudioQualityLevel=1"));
        assert!(fs::read_to_string(&valorant)?.contains("AudioQualityLevel=2"));

        store.set_config(tft_source, serde_json::json!(""))?;
        store.set_config(
            valorant_source,
            serde_json::json!(profiles[0].directory_name),
        )?;
        deploy_with(&store, local, |target| target != Target::ValorantHost)?;
        assert!(fs::read_to_string(&valorant)?.contains("AudioQualityLevel=2"));
        fs::write(&tft, ini("/Script/TFTSettings.TFTUserSettings", 0))?;
        deploy_with(&store, local, |_| true)?;
        assert!(fs::read_to_string(tft)?.contains("AudioQualityLevel=0"));
        assert!(fs::read_to_string(valorant)?.contains("AudioQualityLevel=1"));
        Ok(())
    }

    #[test]
    fn valorant_merges_host_audio_and_preserves_other_sections() {
        let host = "[/Script/ShooterGame.ShooterGameUserSettings]\nAudioQualityLevel=1\n[UserInfo]\nLastKnownUser=owner\n";
        let source = host
            .replace("Level=1", "Level=2")
            .replace("=owner", "=not-owner");
        assert_eq!(
            merge_text(
                Target::ValorantHost,
                host,
                capture_text(Target::ValorantHost, &source)
            ),
            Some(host.replace("Level=1", "Level=2"))
        );
    }

    #[test]
    fn settings_snapshot_cannot_cross_games() {
        let destination = "[ScalabilityGroups]\nsg.TextureQuality=1\n";
        let source = "[ScalabilityGroups]\nsg.TextureQuality=2\n";
        let snapshot = capture_text(Target::Tft, source);
        assert!(merge_text(Target::ValorantHost, destination, snapshot).is_none());
        assert_eq!(
            merge_text(Target::Tft, destination, capture_text(Target::Tft, source)).as_deref(),
            Some(source)
        );
    }
}
