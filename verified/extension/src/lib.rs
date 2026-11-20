use godot::prelude::*;
use riot_verified_core::{choose_slot, safe_component};
use std::{collections::HashSet, fs, path::Path};

struct RiotVerifiedExtension;

// SAFETY: All Godot bindings use the generated godot-rust interface.
#[gdextension]
unsafe impl ExtensionLibrary for RiotVerifiedExtension {}

#[derive(GodotClass)]
#[class(base = RefCounted, init)]
struct VerifiedProfileAllocator {}

#[godot_api]
impl VerifiedProfileAllocator {
    /// Resolves against a snapshot; callers must serialize profile mutations.
    #[func]
    fn resolve_directory(
        &self,
        profile_name: GString,
        profiles_root: GString,
        reserved: PackedStringArray,
        create: bool,
    ) -> GString {
        match resolve(
            &profile_name.to_string(),
            &profiles_root.to_string(),
            &reserved,
        ) {
            Ok(name) => {
                if create {
                    // create_dir fails if another process won the race. Never
                    // adopt an existing directory as a new profile's storage.
                    if let Err(error) =
                        fs::create_dir(Path::new(&profiles_root.to_string()).join(&name))
                    {
                        godot_error!("VerifiedProfileAllocator: cannot reserve directory: {error}");
                        return GString::new();
                    }
                }
                name.as_str().into()
            }
            Err(error) => {
                godot_error!("VerifiedProfileAllocator: {error}");
                GString::new()
            }
        }
    }
}

fn resolve(name: &str, root: &str, reserved: &PackedStringArray) -> Result<String, String> {
    let root = Path::new(root);
    if !root.is_absolute() {
        return Err("profile root must be an absolute path".into());
    }
    fs::create_dir_all(root).map_err(|e| format!("cannot create profile root: {e}"))?;
    // ASCII output has unambiguous Windows case folding. The prefix avoids
    // reserved device names; the bounded stem leaves room for numeric suffixes.
    let stem: String = name
        .chars()
        .take(80)
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let base = format!("profile_{stem}");
    let mut used: HashSet<String> = reserved
        .as_slice()
        .iter()
        .map(|s| s.to_string().to_ascii_lowercase())
        .collect();
    match fs::read_dir(root) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|e| format!("cannot read profile entry: {e}"))?;
                // Include files and links too: neither is a usable destination.
                if let Some(name) = entry.file_name().to_str() {
                    used.insert(name.to_ascii_lowercase());
                }
            }
        }
        Err(error) => return Err(format!("cannot read profile root: {error}")),
    }
    // N occupied names cannot occupy all N+1 distinct candidates.
    let count = used.len().checked_add(1).ok_or("too many reserved names")?;
    let candidates: Vec<String> = (0..count)
        .map(|slot| {
            if slot == 0 {
                base.clone()
            } else {
                format!("{base}_{}", slot + 1)
            }
        })
        .collect();
    let occupied: Vec<bool> = candidates
        .iter()
        .map(|candidate| used.contains(candidate))
        .collect();
    let slot = choose_slot(&occupied);
    let candidate = candidates.get(slot).ok_or("no free directory candidate")?;
    if !safe_component(&candidate.as_bytes().to_vec()) {
        return Err("allocator produced an unsafe directory component".into());
    }
    Ok(candidate.clone())
}
