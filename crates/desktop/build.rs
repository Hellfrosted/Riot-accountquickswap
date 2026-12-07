use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Emits the preset gallery list from the artwork directory. Files are named
/// `NNN-<preset>.webp`; the numeric prefix fixes gallery order and is stripped
/// from the `preset/<preset>.webp` paths that profiles persist.
fn generate_presets() {
    let dir = Path::new("assets/backgrounds/profiles_bg");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut files: Vec<(String, String, String)> = Vec::new();
    for entry in fs::read_dir(dir).expect("preset artwork directory must exist") {
        let name = entry
            .expect("readable directory entry")
            .file_name()
            .into_string()
            .expect("preset filenames are UTF-8");
        let Some(stripped) = name.strip_suffix(".webp") else {
            continue;
        };
        let (prefix, rest) = stripped
            .split_once('-')
            .unwrap_or_else(|| panic!("preset {name} must start with a NNN- order prefix"));
        assert!(
            prefix.len() == 3 && prefix.bytes().all(|byte| byte.is_ascii_digit()),
            "preset {name} must start with a three-digit order prefix"
        );
        files.push((prefix.to_owned(), rest.to_owned(), name));
    }
    assert!(!files.is_empty(), "no preset artwork found");
    files.sort();
    let mut code = String::from("pub const PRESETS: &[(&str, &[u8])] = &[\n");
    for (_, rest, name) in &files {
        // Absolute paths: include_bytes! resolves relative to the generated
        // file in OUT_DIR, not to assets.rs.
        code.push_str(&format!(
            "    (\"preset/{rest}.webp\", const {{ checked(include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/assets/backgrounds/profiles_bg/{name}\"))) }} as &[u8]),\n"
        ));
    }
    code.push_str("];\n");
    let out = Path::new(&env::var_os("OUT_DIR").unwrap()).join("presets.rs");
    fs::write(out, code).expect("write generated preset list");
}

fn main() {
    generate_presets();
    println!("cargo::rerun-if-changed=app.rc");
    println!("cargo::rerun-if-changed=assets/icon.ico");

    if !env::var("TARGET").unwrap().ends_with("-windows-msvc") {
        return;
    }

    let host = env::var("HOST").unwrap();
    let (arch, _) = host.split_once('-').unwrap();
    let compiler = find_msvc_tools::find_windows_sdk(arch)
        .and_then(|sdk| {
            sdk.path()
                .map(|dir| dir.join("rc.exe"))
                .find(|p| p.is_file())
        })
        .expect("Could not find rc.exe. Install the Windows SDK with Visual Studio Build Tools.");
    let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app.res");
    let status = Command::new(compiler)
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("app.rc")
        .status()
        .expect("Could not run the Windows resource compiler");
    assert!(
        status.success(),
        "Windows resource compiler failed: {status}"
    );

    println!(
        "cargo::rustc-link-arg-bin=riot-switcher={}",
        resource.display()
    );
}
