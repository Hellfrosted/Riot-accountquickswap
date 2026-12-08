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

/// Refuse stale snapshots rather than overwriting current settings.
const MAX_SNAPSHOT_AGE_SECS: u64 = 90 * 24 * 60 * 60;

const MAX_INI_BYTES: u64 = 4 * 1024 * 1024;
const SCALABILITY: &str = "scalabilitygroups";
const ENGINE_SECTION: &str = "/Script/Engine.GameUserSettings";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Tft,
    ValorantHost,
    ValorantAccount,
}

impl Target {
    const ALL: [Self; 3] = [Self::Tft, Self::ValorantHost, Self::ValorantAccount];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Tft => "SyncTftSettings",
            Self::ValorantHost | Self::ValorantAccount => "SyncValorantSettings",
        }
    }

    pub const fn source_key(self) -> &'static str {
        match self {
            Self::Tft => "TftSettingsSourceDirectory",
            Self::ValorantHost | Self::ValorantAccount => "ValorantSettingsSourceDirectory",
        }
    }

    const fn section(self) -> &'static str {
        match self {
            Self::Tft => "/script/tftsettings.tftusersettings",
            Self::ValorantHost => "/script/shootergame.shootergameusersettings",
            Self::ValorantAccount => "settings",
        }
    }

    fn file(self, root: &Path) -> io::Result<PathBuf> {
        let relative = match self {
            Self::Tft => "TFT/Saved/Config/WindowsClient/GameUserSettings.ini",
            Self::ValorantHost => "VALORANT/Saved/Config/WindowsClient/GameUserSettings.ini",
            // Only used to identify the source account folder at capture.
            Self::ValorantAccount => "VALORANT/Saved/Config/WindowsClient/RiotLocalMachine.ini",
        };
        contained_path(root, relative, true)
    }

    fn snapshot(self, store: &Store, source: &Profile) -> io::Result<PathBuf> {
        let name = match self {
            Self::Tft => "tft-settings.json",
            Self::ValorantHost => "valorant-host-settings.json",
            Self::ValorantAccount => "valorant-account-settings.json",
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
            Self::ValorantHost | Self::ValorantAccount => {
                ["VALORANT.exe", "VALORANT-Win64-Shipping.exe"]
            }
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
    Signed,
    Count,
    Mode,
    Fps,
    Scale,
    Quality,
    TftAudio,
    TftGraphics,
    TftSocial,
    SignedPair,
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
        if section == ENGINE_SECTION {
            return match key {
                "busedesiredscreenheight" => Some(Self::Bool),
                _ => None,
            };
        }
        if section == "settings" {
            // VALORANT per-account RiotUserSettings: typed EAres scalar keys
            // only. EAresStringSettingName blobs (crosshair JSON carrying the
            // Riot ID profile name, seen-state) never sync.
            let typed = [
                ("earesboolsettingname::", Self::Bool),
                ("earesfloatsettingname::", Self::Fps),
                ("earesintsettingname::", Self::Count),
            ]
            .iter()
            .find_map(|(prefix, kind)| key.strip_prefix(prefix).map(|name| (*kind, name)));
            let (kind, name) = typed?;
            let valid_name = !name.is_empty()
                && name.len() <= 64
                && name.bytes().all(|b| b.is_ascii_alphanumeric());
            return valid_name.then_some(kind);
        }
        match key {
            "busevsync"
            | "busedynamicresolution"
            | "bshouldletterbox"
            | "blastconfirmedshouldletterbox"
            | "busehdrdisplayoutput"
            | "bpushoptinenabled" => Some(Self::Bool),
            "audioqualitylevel" | "lastconfirmedaudioqualitylevel" => Some(Self::Quality),
            "audiosettings" if target == Target::Tft => Some(Self::TftAudio),
            "graphicssettings" if target == Target::Tft => Some(Self::TftGraphics),
            "socialsettings" if target == Target::Tft => Some(Self::TftSocial),
            "windowpositions" | "lastwindowedresolution" if target == Target::Tft => {
                Some(Self::SignedPair)
            }
            "resolutionsizex"
            | "resolutionsizey"
            | "lastuserconfirmedresolutionsizex"
            | "lastuserconfirmedresolutionsizey"
            | "desiredscreenwidth"
            | "desiredscreenheight"
            | "lastuserconfirmeddesiredscreenwidth"
            | "lastuserconfirmeddesiredscreenheight"
            | "hdrdisplayoutputnits" => Some(Self::Size),
            "windowposx" | "windowposy" => Some(Self::Signed),
            "fullscreenmode" | "lastconfirmedfullscreenmode" | "preferredfullscreenmode" => {
                Some(Self::Mode)
            }
            "frameratelimit" => Some(Self::Fps),
            _ => None,
        }
    }

    fn accepts(self, value: &str) -> bool {
        match self {
            Self::Bool => value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false"),
            Self::Size => numeric(value, 1.0..=32768.0, false),
            Self::Signed => signed_int(value),
            Self::Count => numeric(value, 0.0..=1_000_000.0, false),
            Self::Mode => numeric(value, 0.0..=2.0, false),
            Self::Fps => numeric(value, 0.0..=10000.0, true),
            Self::Scale => numeric(value, 0.0..=100.0, true),
            Self::Quality => numeric(value, 0.0..=4.0, false),
            Self::TftAudio => tft_audio(value),
            Self::TftGraphics => tft_graphics(value),
            Self::TftSocial => tft_social(value),
            Self::SignedPair => tft_signed_pair(value),
        }
    }
}

fn numeric(value: &str, range: RangeInclusive<f64>, dot: bool) -> bool {
    decimal_token(value.as_bytes(), dot)
        && value
            .parse::<f64>()
            .is_ok_and(|number| range.contains(&number))
}

fn signed_int(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    decimal_token(digits.as_bytes(), false)
        && value
            .parse::<i64>()
            .is_ok_and(|number| (-32768..=32768).contains(&number))
}

fn signed_float(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    decimal_token(digits.as_bytes(), true)
        && value
            .parse::<f64>()
            .is_ok_and(|number| (-100_000.0..=100_000.0).contains(&number))
}

// `(X=0,Y=0)` window placement tuples.
fn tft_signed_pair(value: &str) -> bool {
    let Some(fields) = value
        .strip_prefix('(')
        .and_then(|value| value.strip_suffix(')'))
    else {
        return false;
    };
    let mut seen = std::collections::BTreeSet::new();
    fields.split(',').all(|field| {
        let Some((key, field_value)) = field.split_once('=') else {
            return false;
        };
        matches!(key, "X" | "Y") && signed_int(field_value) && seen.insert(key)
    }) && seen.len() == 2
}

fn split_top_level(fields: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut quoted = false;
    let mut start = 0;
    for (index, byte) in fields.bytes().enumerate() {
        match byte {
            b'"' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            b',' if !quoted && depth == 0 => {
                parts.push(&fields[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if depth != 0 || quoted {
        return None;
    }
    parts.push(&fields[start..]);
    Some(parts)
}

// TFT social/chat preferences tuple, including the nested chatbox delta.
fn tft_social(value: &str) -> bool {
    let Some(fields) = value
        .strip_prefix('(')
        .and_then(|value| value.strip_suffix(')'))
    else {
        return false;
    };
    let Some(parts) = split_top_level(fields) else {
        return false;
    };
    let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    parts.iter().all(|field| {
        let Some((key, field_value)) = field.split_once('=') else {
            return false;
        };
        let valid = match key {
            "FriendsListSortKey" => field_value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .is_some_and(|word| {
                    !word.is_empty()
                        && word.len() <= 32
                        && word
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                }),
            "bEnableInGameChat"
            | "bEnableChatLanguageFilter"
            | "bHideMyName"
            | "bHideOtherNames"
            | "bHideMyInfo" => ValueKind::Bool.accepts(field_value),
            "ChatboxLocalPositionDelta" => {
                let Some(inner) = field_value
                    .strip_prefix('(')
                    .and_then(|value| value.strip_suffix(')'))
                else {
                    return false;
                };
                let mut axes: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
                inner.split(',').all(|pair| {
                    let Some((coordinate, delta)) = pair.split_once('=') else {
                        return false;
                    };
                    matches!(coordinate, "X" | "Y")
                        && signed_float(delta)
                        && axes.insert(coordinate)
                }) && axes.len() == 2
            }
            _ => false,
        };
        valid && seen.insert(key)
    }) && seen.len() == 7
}

// TFT mixer is an Unreal tuple with two fixed channel lists; reject unfamiliar fields.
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
    /// VALORANT account folder the snapshot came from (deploy skips it).
    #[serde(default)]
    source_folder: String,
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
    let mut seen_engine = false;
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
                } else if name.eq_ignore_ascii_case(ENGINE_SECTION) {
                    (&mut seen_engine, ENGINE_SECTION)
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
            .or_insert_with(|| {
                (!operator).then_some(Entry {
                    kind,
                    value: start..start + value.len(),
                })
            });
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
        source_folder: String::new(),
    }
}

fn merge_text(target: Target, ini: &str, snapshot: &Snapshot) -> Option<String> {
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
    let mut merged = ini.as_bytes().to_vec();
    for (range, value) in updates.into_iter().rev() {
        merged = replace_value(&merged, range.start, range.end, value.as_bytes())?;
    }
    String::from_utf8(merged).ok()
}

pub fn read_settings(path: &Path) -> io::Result<Option<String>> {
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

pub fn write_settings(
    path: &Path,
    updated: &str,
    can_publish: impl FnOnce() -> io::Result<bool>,
) -> io::Result<()> {
    write_bytes(path, updated.as_bytes(), can_publish)
}

fn write_bytes(
    path: &Path,
    bytes: &[u8],
    can_publish: impl FnOnce() -> io::Result<bool>,
) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "Missing settings folder."))?;
    let mut stage = tempfile::NamedTempFile::new_in(parent)?;
    stage.write_all(bytes)?;
    stage.as_file().sync_all()?;
    if can_publish()? {
        stage.persist(path).map_err(|error| error.error)?;
    }
    Ok(())
}

fn read_bytes_bounded(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let bytes = crate::store::read_bounded(file, max)?;
    Ok((bytes.len() as u64 <= max).then_some(bytes))
}

/// Every `<guid>-<shard>` folder holding a RiotUserSettings.ini.
fn valorant_account_folders(local: &Path) -> io::Result<Vec<PathBuf>> {
    let root = contained_path(local, "VALORANT/Saved/Config", true)?;
    let mut folders = Vec::new();
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(folders),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.is_empty()
            || name.len() > 80
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || crate::storage::reject_reparse_point(&path).is_err()
        {
            continue;
        }
        if contained_path(&path, "Windows/RiotUserSettings.ini", true)
            .is_ok_and(|file| file.is_file())
        {
            folders.push(path);
        }
    }
    folders.sort();
    Ok(folders)
}

fn valorant_last_known_user(local: &Path) -> io::Result<Option<String>> {
    let path = contained_path(
        local,
        "VALORANT/Saved/Config/WindowsClient/RiotLocalMachine.ini",
        true,
    )?;
    let Some(text) = read_settings(&path)? else {
        return Ok(None);
    };
    for line in text.lines() {
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "LastKnownUser"
        {
            let value = value.trim();
            let valid = !value.is_empty()
                && value.len() <= 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-');
            return Ok(valid.then(|| value.to_owned()));
        }
    }
    Ok(None)
}

fn folder_matches_guid(folder: &Path, guid: &str) -> bool {
    folder
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case(guid)
                || name
                    .to_ascii_lowercase()
                    .starts_with(&format!("{}-", guid.to_ascii_lowercase()))
        })
}

/// The account folder the running profile belongs to, via `RiotLocalMachine`.
fn valorant_source_folder(local: &Path) -> io::Result<Option<PathBuf>> {
    let folders = valorant_account_folders(local)?;
    let known = valorant_last_known_user(local)?;
    Ok(match &known {
        Some(guid) => folders
            .into_iter()
            .find(|folder| folder_matches_guid(folder, guid)),
        None if folders.len() == 1 => folders.into_iter().next(),
        None => None,
    })
}

fn capture_account(store: &Store, local: &Path, previous: &Profile) -> io::Result<()> {
    let Some(folder) = valorant_source_folder(local)? else {
        return Ok(());
    };
    let folder = &folder;
    let file = contained_path(folder, "Windows/RiotUserSettings.ini", true)?;
    let Some(ini) = read_settings(&file)? else {
        return Ok(());
    };
    let mut snapshot = capture_text(Target::ValorantAccount, &ini);
    if snapshot.values.is_empty() {
        return Ok(());
    }
    snapshot.captured_at_unix = now_unix();
    folder
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .clone_into(&mut snapshot.source_folder);
    write_json(
        &Target::ValorantAccount.snapshot(store, previous)?,
        &snapshot,
    )
}

fn deploy_account(
    store: &Store,
    local: &Path,
    source: &Profile,
    stopped: &impl Fn(Target) -> bool,
) -> io::Result<()> {
    let Some(snapshot): Option<Snapshot> =
        read_json(&Target::ValorantAccount.snapshot(store, source)?)?
    else {
        return Ok(());
    };
    if snapshot.captured_at_unix != 0
        && now_unix().saturating_sub(snapshot.captured_at_unix) > MAX_SNAPSHOT_AGE_SECS
    {
        return Ok(());
    }
    if !stopped(Target::ValorantAccount) {
        return Ok(());
    }
    for folder in valorant_account_folders(local)? {
        let folder_name = folder
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !snapshot.source_folder.is_empty() && folder_name == snapshot.source_folder {
            continue;
        }
        let file = contained_path(&folder, "Windows/RiotUserSettings.ini", true)?;
        let Some(original) = read_settings(&file)? else {
            continue;
        };
        let Some(updated) = merge_text(Target::ValorantAccount, &original, &snapshot) else {
            continue;
        };
        write_settings(&file, &updated, || {
            Ok(stopped(Target::ValorantAccount)
                && read_settings(&file)?.as_deref() == Some(original.as_str()))
        })?;
    }
    Ok(())
}

/// Writes the host snapshot into every other account folder's host file,
/// which is where the scalability groups live on current VALORANT builds.
fn deploy_host_to_account_folders(
    local: &Path,
    snapshot: &Snapshot,
    stopped: &impl Fn(Target) -> bool,
) -> io::Result<()> {
    if !stopped(Target::ValorantHost) {
        return Ok(());
    }
    for folder in valorant_account_folders(local)? {
        let folder_name = folder
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !snapshot.source_folder.is_empty() && folder_name == snapshot.source_folder {
            continue;
        }
        let file = contained_path(&folder, "WindowsClient/GameUserSettings.ini", true)?;
        let Some(original) = read_settings(&file)? else {
            continue;
        };
        let Some(updated) = merge_text(Target::ValorantHost, &original, snapshot) else {
            continue;
        };
        write_settings(&file, &updated, || {
            Ok(stopped(Target::ValorantHost)
                && read_settings(&file)?.as_deref() == Some(original.as_str()))
        })?;
    }
    Ok(())
}

fn tft_input_file(local: &Path) -> io::Result<PathBuf> {
    contained_path(
        local,
        "TFT/Saved/SaveGames/EnhancedInputUserSettings.sav",
        true,
    )
}

fn tft_input_snapshot(store: &Store, profile: &Profile) -> io::Result<PathBuf> {
    contained_path(
        &store.profile_directory(&profile.directory_name)?,
        "tft-enhanced-input.sav",
        false,
    )
}

fn capture_tft_input(store: &Store, local: &Path, previous: &Profile) -> io::Result<()> {
    let Some(bytes) = read_bytes_bounded(&tft_input_file(local)?, MAX_INI_BYTES)? else {
        return Ok(());
    };
    let destination = tft_input_snapshot(store, previous)?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    write_bytes(&destination, &bytes, || Ok(true))
}

fn deploy_tft_input(
    store: &Store,
    local: &Path,
    source: &Profile,
    stopped: &impl Fn(Target) -> bool,
) -> io::Result<()> {
    let Some(bytes) = read_bytes_bounded(&tft_input_snapshot(store, source)?, MAX_INI_BYTES)?
    else {
        return Ok(());
    };
    let live = tft_input_file(local)?;
    let Some(original) = read_bytes_bounded(&live, MAX_INI_BYTES)? else {
        return Ok(());
    };
    if original == bytes {
        return Ok(());
    }
    write_bytes(&live, &bytes, || {
        Ok(stopped(Target::Tft)
            && read_bytes_bounded(&live, MAX_INI_BYTES)?.as_deref() == Some(original.as_slice()))
    })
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
        if target == Target::ValorantAccount {
            capture_account(store, local, previous)?;
            continue;
        }
        if target == Target::Tft {
            capture_tft_input(store, local, previous)?;
        }
        let Some(ini) = read_settings(&target.file(local)?)? else {
            continue;
        };
        let mut snapshot = capture_text(target, &ini);
        if target == Target::ValorantHost
            && let Some(folder) = valorant_source_folder(local)?
        {
            // The per-account host file carries the scalability groups the
            // machine-level file may not have; its values win on overlap.
            let file = contained_path(&folder, "WindowsClient/GameUserSettings.ini", true)?;
            if let Some(account_ini) = read_settings(&file)? {
                snapshot
                    .values
                    .extend(capture_text(target, &account_ini).values);
                folder
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .clone_into(&mut snapshot.source_folder);
            }
        }
        snapshot.captured_at_unix = now_unix();
        if !snapshot.values.is_empty() {
            write_json(&target.snapshot(store, previous)?, &snapshot)?;
        }
    }
    Ok(())
}

pub fn deploy(store: &Store, local: &Path) -> io::Result<()> {
    // One lazy snapshot for all targets; publish guard re-reads settings file.
    let processes: std::cell::OnceCell<io::Result<Vec<(String, u32)>>> = std::cell::OnceCell::new();
    deploy_with(store, local, |target| {
        processes
            .get_or_init(|| session::process_snapshot_matching(&TARGET_IMAGES))
            .as_ref()
            .is_ok_and(|snapshot| target.stopped(snapshot))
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
        if target == Target::ValorantAccount {
            deploy_account(store, local, source, &stopped)?;
            continue;
        }
        if target == Target::Tft {
            deploy_tft_input(store, local, source, &stopped)?;
        }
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
        if target == Target::ValorantHost {
            deploy_host_to_account_folders(local, &snapshot, &stopped)?;
        }
        let Some(updated) = merge_text(target, &original, &snapshot) else {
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
        let ini = |volume: &str, scale: &str, id: &str, hide_name: &str, window_x: &str| {
            format!(
                concat!(
                    "\u{feff}[/Script/TFTSettings.TFTUserSettings]\r\n",
                    "AudioSettings=(Volumes=((Global, {}),(Music, 0.2),(SFX, 0.75),(Voice, 0.75),(Ambience, 0.75)),InGameVolumes=((Global, 0.5),(Music, 0.2),(SFX, 0.75),(Voice, 0.75),(Ambience, 0.75)),bPlayArenaMusicTrack=True)\r\n",
                    "GraphicsSettings=(bBatterySaverMode=False,bPerformanceMode=False,bDynamicShadowsEnabled=True,PreferredFrameRateLimit=120.000000,QualitySettingPreset=2,RenderResolutionScale=100,AutomaticGraphicsMode=1,UIScale={})\r\n",
                    "SocialSettings=(FriendsListSortKey=\"key_default\",bEnableInGameChat=True,bEnableChatLanguageFilter=False,bHideMyName={},bHideOtherNames=False,bHideMyInfo=False,ChatboxLocalPositionDelta=(X=-10.5,Y=20.25))\r\n",
                    "WindowPositions=(X={},Y=0)\r\n",
                    "bPushOptInEnabled=False\r\n",
                    "TelemetrySettings=(SamplingRate=1.0,OtelCollectorUrl=\"https://example.invalid\")\r\n",
                    "LastPlayedRankedGameId={}\r\n"
                ),
                volume, scale, hide_name, window_x, id
            )
        };
        let source = ini("0.2", "1.2", "source-id", "True", "-5");
        let destination = ini("0.8", "1.0", "destination-id", "False", "3");
        assert_eq!(
            merge_text(
                Target::Tft,
                &destination,
                &capture_text(Target::Tft, &source)
            ),
            Some(ini("0.2", "1.2", "destination-id", "True", "-5"))
        );
        let unknown = destination
            .replace("Ambience", "AccountId")
            .replace("UIScale", "ClientId");
        assert!(
            merge_text(
                Target::Tft,
                &destination,
                &capture_text(Target::Tft, &unknown)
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
        let host = "[/Script/ShooterGame.ShooterGameUserSettings]\nAudioQualityLevel=1\nDesiredScreenWidth=1280\nbShouldLetterbox=False\nbUseHDRDisplayOutput=False\nWindowPosX=0\n[/Script/Engine.GameUserSettings]\nbUseDesiredScreenHeight=False\n[UserInfo]\nLastKnownUser=owner\n";
        let source = host
            .replace("Level=1", "Level=2")
            .replace("DesiredScreenWidth=1280", "DesiredScreenWidth=2560")
            .replace("bShouldLetterbox=False", "bShouldLetterbox=True")
            .replace("bUseHDRDisplayOutput=False", "bUseHDRDisplayOutput=True")
            .replace("WindowPosX=0", "WindowPosX=-100")
            .replace(
                "bUseDesiredScreenHeight=False",
                "bUseDesiredScreenHeight=True",
            )
            .replace("=owner", "=not-owner");
        let expected = host
            .replace("Level=1", "Level=2")
            .replace("DesiredScreenWidth=1280", "DesiredScreenWidth=2560")
            .replace("bShouldLetterbox=False", "bShouldLetterbox=True")
            .replace("bUseHDRDisplayOutput=False", "bUseHDRDisplayOutput=True")
            .replace("WindowPosX=0", "WindowPosX=-100")
            .replace(
                "bUseDesiredScreenHeight=False",
                "bUseDesiredScreenHeight=True",
            );
        assert_eq!(
            merge_text(
                Target::ValorantHost,
                host,
                &capture_text(Target::ValorantHost, &source)
            ),
            Some(expected)
        );
    }

    #[test]
    fn settings_snapshot_cannot_cross_games() {
        let destination = "[ScalabilityGroups]\nsg.TextureQuality=1\n";
        let source = "[ScalabilityGroups]\nsg.TextureQuality=2\n";
        let snapshot = capture_text(Target::Tft, source);
        assert!(merge_text(Target::ValorantHost, destination, &snapshot).is_none());
        assert_eq!(
            merge_text(Target::Tft, destination, &capture_text(Target::Tft, source)).as_deref(),
            Some(source)
        );
    }

    #[test]
    fn valorant_account_scalars_sync_without_string_blobs() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path().join("store"))?;
        for name in ["Source", "Other"] {
            let mut profile = Profile::empty();
            profile.profile_name = name.into();
            store.save_profile(None, profile)?;
        }
        let profiles = store.profiles().to_vec();
        let local = root.path();
        let config_root = local.join("VALORANT/Saved/Config");
        let account_ini = |sensitivity: &str, owner: &str| {
            format!(
                "[Settings]\nEAresFloatSettingName::MouseSensitivity={sensitivity}\nEAresIntSettingName::VoiceVolume=44\nEAresBoolSettingName::EnableHRTF=True\nEAresStringSettingName::CrosshairProfileName={owner}\nEAresStringSettingName::SavedCrosshairProfileData=\"{{\\\"profileName\\\":\\\"{owner}\\\"}}\"\n"
            )
        };
        let source_dir = config_root.join("aaaaaaaa-1111-2222-3333-444444444444-na/Windows");
        fs::create_dir_all(&source_dir)?;
        fs::write(
            source_dir.join("RiotUserSettings.ini"),
            account_ini("0.9", "SourceName"),
        )?;
        let other_dir = config_root.join("bbbbbbbb-1111-2222-3333-444444444444-eu/Windows");
        fs::create_dir_all(&other_dir)?;
        fs::write(
            other_dir.join("RiotUserSettings.ini"),
            account_ini("0.5", "OtherName"),
        )?;
        let machine = config_root.join("WindowsClient");
        fs::create_dir_all(&machine)?;
        fs::write(
            machine.join("RiotLocalMachine.ini"),
            "[UserInfo]\nLastKnownUser=aaaaaaaa-1111-2222-3333-444444444444\n",
        )?;
        store.set_config("SyncValorantSettings", serde_json::json!(true))?;
        store.set_config(
            "ValorantSettingsSourceDirectory",
            serde_json::json!(profiles[0].directory_name),
        )?;
        capture_account(&store, local, &profiles[0])?;
        deploy_with(&store, local, |_| true)?;
        let merged = fs::read_to_string(other_dir.join("RiotUserSettings.ini"))?;
        assert!(merged.contains("MouseSensitivity=0.9"), "{merged}");
        assert!(
            merged.contains("CrosshairProfileName=OtherName"),
            "{merged}"
        );
        assert!(merged.contains("OtherName"), "{merged}");
        assert!(!merged.contains("SourceName"), "{merged}");
        let untouched = fs::read_to_string(source_dir.join("RiotUserSettings.ini"))?;
        assert!(untouched.contains("MouseSensitivity=0.9"), "{untouched}");
        Ok(())
    }

    #[test]
    fn valorant_host_scalability_flows_through_account_folders() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path().join("store"))?;
        for name in ["Source", "Other"] {
            let mut profile = Profile::empty();
            profile.profile_name = name.into();
            store.save_profile(None, profile)?;
        }
        let profiles = store.profiles().to_vec();
        let local = root.path();
        let config_root = local.join("VALORANT/Saved/Config");
        let host_ini = |width: &str, texture: &str| {
            format!(
                "[/Script/ShooterGame.ShooterGameUserSettings]\nResolutionSizeX={width}\nAudioQualityLevel=0\n[ScalabilityGroups]\nsg.TextureQuality={texture}\n"
            )
        };
        let machine_dir = config_root.join("WindowsClient");
        fs::create_dir_all(&machine_dir)?;
        fs::write(
            machine_dir.join("GameUserSettings.ini"),
            "[/Script/ShooterGame.ShooterGameUserSettings]\nResolutionSizeX=1111\nAudioQualityLevel=0\n",
        )?;
        fs::write(
            machine_dir.join("RiotLocalMachine.ini"),
            "[UserInfo]\nLastKnownUser=aaaaaaaa-1111-2222-3333-444444444444\n",
        )?;
        let source_host = config_root
            .join("aaaaaaaa-1111-2222-3333-444444444444-na/WindowsClient/GameUserSettings.ini");
        fs::create_dir_all(source_host.parent().expect("parent"))?;
        fs::write(&source_host, host_ini("2222", "0"))?;
        let source_account = config_root
            .join("aaaaaaaa-1111-2222-3333-444444444444-na/Windows/RiotUserSettings.ini");
        fs::create_dir_all(source_account.parent().expect("parent"))?;
        fs::write(&source_account, "[Settings]\n")?;
        let other_host = config_root
            .join("bbbbbbbb-1111-2222-3333-444444444444-eu/WindowsClient/GameUserSettings.ini");
        fs::create_dir_all(other_host.parent().expect("parent"))?;
        fs::write(&other_host, host_ini("999", "3"))?;
        let other_account = config_root
            .join("bbbbbbbb-1111-2222-3333-444444444444-eu/Windows/RiotUserSettings.ini");
        fs::create_dir_all(other_account.parent().expect("parent"))?;
        fs::write(&other_account, "[Settings]\n")?;
        store.set_config("SyncValorantSettings", serde_json::json!(true))?;
        store.set_config(
            "ValorantSettingsSourceDirectory",
            serde_json::json!(profiles[0].directory_name),
        )?;
        capture(&store, local, &profiles[0])?;
        deploy_with(&store, local, |_| true)?;
        let merged = fs::read_to_string(&other_host)?;
        assert!(merged.contains("sg.TextureQuality=0"), "{merged}");
        assert!(merged.contains("ResolutionSizeX=2222"), "{merged}");
        let machine = fs::read_to_string(machine_dir.join("GameUserSettings.ini"))?;
        assert!(machine.contains("ResolutionSizeX=2222"), "{machine}");
        Ok(())
    }

    #[test]
    fn tft_input_save_round_trips_through_the_source_snapshot() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let mut store = Store::open(root.path().join("store"))?;
        for name in ["Source", "Other"] {
            let mut profile = Profile::empty();
            profile.profile_name = name.into();
            store.save_profile(None, profile)?;
        }
        let profiles = store.profiles().to_vec();
        let local = root.path();
        let live = local.join("TFT/Saved/SaveGames/EnhancedInputUserSettings.sav");
        fs::create_dir_all(live.parent().expect("parent"))?;
        fs::write(&live, b"source binds")?;
        store.set_config("SyncTftSettings", serde_json::json!(true))?;
        store.set_config(
            "TftSettingsSourceDirectory",
            serde_json::json!(profiles[0].directory_name),
        )?;
        capture_tft_input(&store, local, &profiles[0])?;
        fs::write(&live, b"other binds")?;
        deploy_tft_input(&store, local, &profiles[0], &|_| true)?;
        assert_eq!(fs::read(&live)?, b"source binds");
        Ok(())
    }
}
