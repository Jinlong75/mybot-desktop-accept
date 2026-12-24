//! 写上名字和版本，任务管理器里才看得出它是谁。
use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=helper.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("helper.o");
    let done =
        Command::new("x86_64-w64-mingw32-windres").args(["--codepage=65001", "helper.rc", "-o"]).arg(&out).status();
    assert!(done.is_ok_and(|status| status.success()), "windres failed; install mingw-w64");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
