fn main() {
    #[cfg(target_os = "windows")]
    {
        use std::path::PathBuf;
        use std::process::Command;

        println!("cargo:rerun-if-changed=assets/icon.ico");
        println!("cargo:rerun-if-changed=assets/app.rc");

        let out_dir = match std::env::var_os("OUT_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => return,
        };
        let res_path = out_dir.join("filepad.res");

        let status = Command::new("rc.exe")
            .args(["/nologo", "/fo"])
            .arg(&res_path)
            .arg("assets/app.rc")
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bins={}", res_path.display());
            }
            Ok(s) => {
                println!("cargo:warning=rc.exe exited with status {s}; icon not embedded");
            }
            Err(e) => {
                println!("cargo:warning=could not run rc.exe ({e}); icon not embedded");
            }
        }
    }
}
