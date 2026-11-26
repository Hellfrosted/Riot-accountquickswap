use crate::{
    session,
    store::{Store, read_json, write_json},
};
use riot_storage::contained_path;
use riot_verified_core::video::{decimal_token, replace_value};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, ErrorKind, Read, Write},
    ops::Range,
    path::{Path, PathBuf},
};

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

    fn snapshot(self, store: &Store) -> io::Result<PathBuf> {
        let relative = match self {
            Self::Tft => "shared_video/tft.json",
            Self::ValorantHost => "shared_video/valorant_host.json",
        };
        contained_path(store.root(), relative, true)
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
}

impl ValueKind {
    fn parse(section: &str, key: &str) -> Option<Self> {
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
        };
        decimal_token(value.as_bytes(), dot)
            && value
                .parse::<f64>()
                .is_ok_and(|number| (min..=max).contains(&number))
    }
}

struct Entry {
    kind: ValueKind,
    value: Range<usize>,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    target: Target,
    values: BTreeMap<String, String>,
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
        let Some(kind) = ValueKind::parse(section, &name) else {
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
    Snapshot { target, values }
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

fn read_ini(path: &Path) -> io::Result<Option<String>> {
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

pub fn sync_enabled(store: &Store, key: &str) -> bool {
    let enabled = |key| store.config(key).as_bool().unwrap_or(false);
    let master = store
        .config("SyncSettingsEnabled")
        .as_bool()
        .unwrap_or_else(|| {
            [
                "SyncGameSettings",
                "SyncRiotClientSettings",
                "SyncTftSettings",
                "SyncValorantSettings",
            ]
            .into_iter()
            .any(enabled)
        });
    master && enabled(key)
}

pub fn capture(store: &Store, local: &Path) -> io::Result<()> {
    let mut snapshot_of_processes = None;
    for target in Target::ALL
        .into_iter()
        .filter(|target| sync_enabled(store, target.key()))
    {
        let processes = snapshot_of_processes.get_or_insert_with(session::process_snapshot);
        if !processes
            .as_ref()
            .is_ok_and(|processes| target.stopped(processes))
        {
            continue;
        }
        let Some(ini) = read_ini(&target.file(local)?)? else {
            continue;
        };
        let snapshot = capture_text(target, &ini);
        if !snapshot.values.is_empty() {
            write_json(&target.snapshot(store)?, &snapshot)?;
        }
    }
    Ok(())
}

pub fn deploy(store: &Store, local: &Path) -> io::Result<()> {
    for target in Target::ALL
        .into_iter()
        .filter(|target| sync_enabled(store, target.key()))
    {
        let path = target.file(local)?;
        let Some(original) = read_ini(&path)? else {
            continue;
        };
        let Some(snapshot) = read_json(&target.snapshot(store)?)? else {
            continue;
        };
        let Some(updated) = merge_text(target, &original, snapshot) else {
            continue;
        };
        let Some(parent) = path.parent() else {
            continue;
        };
        let mut stage = tempfile::NamedTempFile::new_in(parent)?;
        stage.write_all(updated.as_bytes())?;
        stage.as_file().sync_all()?;
        if session::process_snapshot().is_ok_and(|processes| target.stopped(&processes))
            && read_ini(&target.file(local)?)?.as_deref() == Some(&original)
        {
            stage.persist(&path).map_err(|error| error.error)?;
        }
    }
    Ok(())
}
