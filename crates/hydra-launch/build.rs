//! Builds the library that lets Wine games follow the Mac's sound output
//! (`src/sikarugir_audio.rs`). Wine runs as x86_64, whatever the Mac is.

use std::path::PathBuf;
use std::process::Command;

const SOURCE: &str = "audio_follow/audio_follow.c";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={SOURCE}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let library = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"))
        .join("libhydra_audio_follow.dylib");
    let status = Command::new("xcrun")
        .args(["--sdk", "macosx", "clang"])
        .args(["-arch", "x86_64", "-mmacosx-version-min=11.0"])
        .args([
            "-dynamiclib",
            "-O2",
            "-Wall",
            "-Wextra",
            "-fvisibility=hidden",
        ])
        .args(["-install_name", "@loader_path/libhydra_audio_follow.dylib"])
        .args(["-compatibility_version", "1.0", "-current_version", "1.0"])
        .args(["-framework", "CoreAudio", "-framework", "AudioToolbox"])
        // the driver finds the rest of AudioUnit through the library
        .arg("-Wl,-reexport_framework,AudioUnit")
        .arg("-o")
        .arg(&library)
        .arg(SOURCE)
        .status()
        .expect("xcrun clang (Xcode's command line tools)");
    assert!(status.success(), "{SOURCE} did not compile");
}
