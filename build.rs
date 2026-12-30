fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/filepad.manifest");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    use std::path::PathBuf;
    use std::process::Command;

    let out_dir = match std::env::var_os("OUT_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => return,
    };

    let major = std::env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "0".to_string());
    let minor = std::env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "5".to_string());
    let patch = std::env::var("CARGO_PKG_VERSION_PATCH").unwrap_or_else(|_| "0".to_string());
    let ver_str = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.5.0".to_string());
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "msvc" {
        let res_path = out_dir.join("filepad.res");
        let status = Command::new("rc.exe")
            .args([
                "/nologo",
                "/DFILEPAD_NO_RC_MANIFEST",
                &format!("/DFILEPAD_VER_MAJOR={major}"),
                &format!("/DFILEPAD_VER_MINOR={minor}"),
                &format!("/DFILEPAD_VER_PATCH={patch}"),
                &format!("/DFILEPAD_VER_STR=\"{ver_str}\""),
                "/fo",
            ])
            .arg(&res_path)
            .arg("assets/app.rc")
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bins={}", res_path.display());
            }
            Ok(s) => {
                println!(
                    "cargo:warning=rc.exe exited with status {s}; Windows resources not embedded"
                );
            }
            Err(e) => {
                println!(
                    "cargo:warning=could not run rc.exe ({e}); Windows resources not embedded"
                );
            }
        }

        if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
            let manifest_path = PathBuf::from(manifest_dir).join("assets/filepad.manifest");
            if manifest_path.exists() {
                println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
                println!(
                    "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
                    manifest_path.display()
                );
            }
        }
    } else if target_env == "gnu" {
        let obj_path = out_dir.join("filepad_res.o");
        let windres = std::env::var("WINDRES").unwrap_or_else(|_| "windres".to_string());
        let status = Command::new(&windres)
            .args([
                "-I",
                "assets",
                &format!("-DFILEPAD_VER_MAJOR={major}"),
                &format!("-DFILEPAD_VER_MINOR={minor}"),
                &format!("-DFILEPAD_VER_PATCH={patch}"),
                &format!("-DFILEPAD_VER_STR=\\\"{ver_str}\\\""),
                "-i",
                "assets/app.rc",
                "-o",
            ])
            .arg(&obj_path)
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bins={}", obj_path.display());
            }
            Ok(s) => {
                println!(
                    "cargo:warning={windres} exited with status {s}; Windows resources not embedded"
                );
            }
            Err(e) => {
                println!(
                    "cargo:warning=could not run {windres} ({e}); Windows resources not embedded"
                );
            }
        }
    }
}
