//! Lets the games of a Sikarugir wrapper follow the Mac's default sound
//! output: Wine alone keeps a game on the device it started with.
//!
//! The wrapper's CoreAudio driver gets `libhydra_audio_follow.dylib`
//! (`audio_follow.c`) in place of its AudioUnit dependency. An inserted
//! library (`DYLD_INSERT_LIBRARIES`) would do without the change, but the
//! wrapper's launcher also runs system tools, and those abort with one.

use std::path::Path;
use std::process::{Command, Stdio};

#[cfg(target_os = "macos")]
const LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libhydra_audio_follow.dylib"));
#[cfg(not(target_os = "macos"))]
const LIBRARY: &[u8] = &[];

const LIBRARY_NAME: &str = "libhydra_audio_follow.dylib";
const LIBRARY_DEPENDENCY: &[u8] = b"@loader_path/libhydra_audio_follow.dylib\0";
const FRAMEWORK_DEPENDENCY: &[u8] =
    b"/System/Library/Frameworks/AudioUnit.framework/Versions/A/AudioUnit\0";
const DRIVERS: &str = "Contents/SharedSupport/wine/lib/wine/x86_64-unix";
const DRIVER_NAME: &str = "winecoreaudio.so";

fn find(bytes: &[u8], wanted: &[u8]) -> Option<usize> {
    bytes.windows(wanted.len()).position(|w| w == wanted)
}

/// The driver with the library in place of the AudioUnit framework, or None
/// when it already has it. The library's path is the shorter one, so the
/// load command keeps its size.
fn redirected(driver: &[u8]) -> Result<Option<Vec<u8>>, String> {
    if find(driver, LIBRARY_DEPENDENCY).is_some() {
        return Ok(None);
    }
    let at = find(driver, FRAMEWORK_DEPENDENCY)
        .ok_or("the wrapper's CoreAudio driver does not load AudioUnit")?;
    let mut changed = driver.to_vec();
    let name = &mut changed[at..at + FRAMEWORK_DEPENDENCY.len()];
    name.fill(0);
    name[..LIBRARY_DEPENDENCY.len()].copy_from_slice(LIBRARY_DEPENDENCY);
    Ok(Some(changed))
}

fn sign(path: &Path) -> Result<(), String> {
    let output = Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("codesign: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "codesign: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Puts the library in the wrapper, once per engine. Files are replaced by
/// a rename: a game that is running keeps the ones it has loaded.
pub fn install(wrapper: &Path) -> Result<(), String> {
    let dir = wrapper.join(DRIVERS);
    let library = dir.join(LIBRARY_NAME);
    if std::fs::read(&library).ok().as_deref() != Some(LIBRARY) {
        let new = dir.join(format!("{LIBRARY_NAME}.new"));
        std::fs::write(&new, LIBRARY)
            .and_then(|()| std::fs::rename(&new, &library))
            .map_err(|e| format!("{}: {e}", library.display()))?;
    }
    let driver = dir.join(DRIVER_NAME);
    let bytes = std::fs::read(&driver).map_err(|e| format!("{}: {e}", driver.display()))?;
    let Some(changed) = redirected(&bytes)? else {
        return Ok(());
    };
    let new = dir.join(format!("{DRIVER_NAME}.new"));
    let result = (|| {
        // the copy keeps the driver's permissions
        std::fs::copy(&driver, &new).map_err(|e| e.to_string())?;
        std::fs::write(&new, &changed).map_err(|e| e.to_string())?;
        sign(&new)?;
        std::fs::copy(&driver, dir.join(format!("{DRIVER_NAME}.original")))
            .map_err(|e| e.to_string())?;
        std::fs::rename(&new, &driver).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_driver_loads_the_library_instead_of_audio_unit() {
        let driver = [b"head\0", FRAMEWORK_DEPENDENCY, b"\0tail"].concat();
        let changed = redirected(&driver).unwrap().unwrap();
        assert_eq!(changed.len(), driver.len());
        assert!(changed.starts_with(b"head\0@loader_path/libhydra_audio_follow.dylib\0"));
        assert!(changed.ends_with(b"\0tail"));
        assert_eq!(find(&changed, b"AudioUnit"), None);
        assert_eq!(redirected(&changed), Ok(None));
    }

    #[test]
    fn a_driver_without_audio_unit_is_left_alone() {
        assert!(redirected(b"something else").is_err());
    }

    /// `HYDRA_TEST_WRAPPER=/a/copy.app cargo test -p hydra-launch -- --ignored`
    #[test]
    #[ignore = "changes the wrapper named in HYDRA_TEST_WRAPPER"]
    fn installs_in_a_wrapper() {
        let wrapper = std::path::PathBuf::from(std::env::var("HYDRA_TEST_WRAPPER").unwrap());
        install(&wrapper).unwrap();
        install(&wrapper).unwrap();
        let driver = std::fs::read(wrapper.join(DRIVERS).join(DRIVER_NAME)).unwrap();
        assert_eq!(redirected(&driver), Ok(None));
    }
}
