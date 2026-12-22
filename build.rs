use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:app.manifest");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/folder.ico");
    println!("cargo:rerun-if-env-changed=RC");
    let rc = env::var_os("RC")
        .map(PathBuf::from)
        .or_else(|| {
            let sdk = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join(r"Windows Kits\10\bin");
            sdk.read_dir()
                .ok()?
                .flatten()
                .map(|v| v.path().join(r"x64\rc.exe"))
                .filter(|p| p.is_file())
                .max()
        })
        .unwrap_or_else(|| "rc.exe".into());
    let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app.res");
    let status = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("assets/app.rc")
        .status()
        .expect("Windows SDK resource compiler required");
    assert!(status.success(), "Could not compile the folder icon");
    println!("cargo:rustc-link-arg={}", resource.display());
}
