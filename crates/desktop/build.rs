use std::{env, path::PathBuf, process::Command};

fn main() {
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
