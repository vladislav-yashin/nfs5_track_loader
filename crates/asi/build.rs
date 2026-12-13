use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=native");
    if env::var("TARGET").unwrap() != "i686-pc-windows-gnu" {
        return;
    }

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut jobs = Vec::new();
    for source in [
        "atlas-queue.cpp",
        "atlas-queue.s",
        "native-queue.cpp",
        "native-queue.s",
        "external-driver.cpp",
        "package-scene.cpp",
        "d3d11-package.cpp",
        "frame-diagnostics.cpp",
    ] {
        let object = out.join(format!("{source}.o"));
        let mut compiler = Command::new("i686-w64-mingw32-g++");
        if source.ends_with(".cpp") {
            // Some callbacks arrive on the game's original 4-byte aligned stack.
            compiler.args([
                "-std=c++20",
                "-O2",
                "-mstackrealign",
                "-msse2",
                "-mfpmath=sse",
                "-DNOMINMAX",
                "-ffunction-sections",
                "-fdata-sections",
            ]);
        }
        let child = compiler
            .arg("-c")
            .arg(format!("native/{source}"))
            .arg("-o")
            .arg(&object)
            .spawn()
            .expect("install the i686 MinGW-w64 C++ toolchain");
        jobs.push((source, object, child));
    }
    let mut failed = Vec::new();
    for (source, object, mut child) in jobs {
        if !child.wait().unwrap().success() {
            failed.push(source);
        }
        println!("cargo:rustc-link-arg={}", object.display());
    }
    assert!(failed.is_empty(), "failed to compile {failed:?}");
    for arg in [
        "-static",
        "-l:libstdc++.a",
        "-l:libgcc_eh.a",
        "-l:libwinpthread.a",
        "-lmingwex",
        "-lgcc",
        "-lmsvcrt",
        "-ld3d11",
        "-ldxgi",
        "-ld3dcompiler",
        "-luser32",
        "-lbcrypt",
        "-lkernel32",
    ] {
        println!("cargo:rustc-link-arg={arg}");
    }
}
