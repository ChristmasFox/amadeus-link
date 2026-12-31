use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=../VERSION");
    let version = include_str!("../VERSION").trim();
    assert!(
        version.split('.').count() == 3
            && version
                .split('.')
                .all(|n| n.parse::<u32>().is_ok_and(|v| v.to_string() == n))
    );
    println!("cargo:rustc-env=AMADEUS_VERSION={version}");
    println!("cargo:rerun-if-changed=src/manage.rc");
    println!("cargo:rerun-if-changed=link/link.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let (mut cmd, file) = if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc" {
        let mut cmd = Command::new("rc.exe");
        cmd.args(["/nologo", "/c65001", "/fo"]);
        (cmd, out.join("manage.res"))
    } else {
        let mut cmd = Command::new(
            env::var_os("WINDRES").unwrap_or_else(|| "x86_64-w64-mingw32-windres".into()),
        );
        cmd.args(["-c", "65001", "-O", "coff", "-o"]);
        (cmd, out.join("manage.o"))
    };
    assert!(
        cmd.arg(&file)
            .arg("src/manage.rc")
            .status()
            .expect("Windows resource compiler")
            .success()
    );
    println!(
        "cargo:rustc-link-arg-bin=amadeus-collector={}",
        file.display()
    );
}
