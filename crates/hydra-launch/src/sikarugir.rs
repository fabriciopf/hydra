//! Windows games on macOS through a Sikarugir wrapper
//! (https://github.com/Sikarugir-App): a Wine `.app` with its own engine,
//! prefix and renderers (DXMT, D3DMetal, DXVK...).
//!
//! The wrapper is the game's `sikarugirWrapperPath`, else the preference of
//! the same name, else `~/Applications/Sikarugir/Hydra.app`, which Hydra
//! makes on the first launch from Sikarugir's Template and an Engine (the
//! ones Sikarugir Creator keeps in `~/Library/Application Support/Sikarugir`,
//! downloaded from Sikarugir's releases when missing).
//!
//! A game without launch options runs with `launcher <exe>`. With options the
//! launcher's own command line drops them, so the wrapper's main program is
//! pointed at the game (a link under `C:\Hydra`) with the options as its
//! "Program Flags", and the launcher runs it.
//!
//! While a game is not the frontmost app it is suspended
//! (`pause_in_background.sh`), and its sound follows the Mac's default output
//! (`sikarugir_audio.rs`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Map, Value};

use crate::{args, launcher_status, restore_startup_environment};

/// The wrapper Hydra makes and uses by default.
pub const DEFAULT_WRAPPER_NAME: &str = "Hydra.app";
/// The game's and the preferences' key for another wrapper.
pub const WRAPPER_KEY: &str = "sikarugirWrapperPath";

const TEMPLATE_NEWEST: &str = "https://sikarugir-app.github.io/Template/NewestVersion.txt";
const TEMPLATE_RELEASES: &str = "https://github.com/Sikarugir-App/Template/releases/download/v1.0/";
const ENGINE_LIST: &str = "https://sikarugir-app.github.io/Engines/EngineList.txt";
const ENGINE_RELEASES: &str = "https://github.com/Sikarugir-App/Engines/releases/download/v1.0/";

const PAUSE_SCRIPT: &str = include_str!("pause_in_background.sh");
/// The script's `$0`, to find and stop it.
const PAUSE_NAME: &str = "hydra-pause-background";

fn home() -> PathBuf {
    hydra_core::wine::home()
}

/// `~/Applications/Sikarugir`, where Sikarugir Creator puts its wrappers.
pub fn wrappers_dir() -> PathBuf {
    home().join("Applications").join("Sikarugir")
}

/// Sikarugir's cache of Templates and Engines.
fn support_dir() -> PathBuf {
    home()
        .join("Library")
        .join("Application Support")
        .join("Sikarugir")
}

pub fn default_wrapper() -> PathBuf {
    wrappers_dir().join(DEFAULT_WRAPPER_NAME)
}

fn launcher(wrapper: &Path) -> PathBuf {
    wrapper.join("Contents").join("MacOS").join("launcher")
}

/// The wrapper's Wine prefix.
pub fn prefix(wrapper: &Path) -> PathBuf {
    wrapper
        .join("Contents")
        .join("SharedSupport")
        .join("prefix")
}

/// A wrapper with an engine and a prefix.
pub fn is_wrapper(path: &Path) -> bool {
    launcher(path).exists()
        && path.join("Contents/SharedSupport/wine/bin/wine").exists()
        && prefix(path).join("drive_c").is_dir()
}

fn text<'a>(map: Option<&'a Map<String, Value>>, key: &str) -> Option<&'a str> {
    map?.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The wrapper the game asks for: its own, the preference's, or None for
/// the default one.
pub fn chosen_wrapper(
    game: Option<&Map<String, Value>>,
    prefs: Option<&Map<String, Value>>,
) -> Option<PathBuf> {
    text(game, WRAPPER_KEY)
        .or_else(|| text(prefs, WRAPPER_KEY))
        .map(PathBuf::from)
}

/// The wrapper the game runs in (it may not exist yet).
pub fn wrapper_for(
    game: Option<&Map<String, Value>>,
    prefs: Option<&Map<String, Value>>,
) -> PathBuf {
    chosen_wrapper(game, prefs).unwrap_or_else(default_wrapper)
}

/// Runs an installer in the wrapper and waits for it to close: Some(0)
/// once its Wine process is gone, else the launcher's exit code. The
/// launcher itself may exit while the program it started still runs.
pub fn run_installer(wrapper: &Path, installer: &Path) -> Result<Option<i32>, String> {
    let mut command = Command::new(launcher(wrapper));
    command.arg(installer);
    restore_startup_environment(&mut command);
    if let Some(dir) = installer.parent() {
        command.current_dir(dir);
    }
    log::info!(
        "Running the installer {} in the Sikarugir wrapper {}",
        installer.display(),
        wrapper.display()
    );
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to start Sikarugir: {e}"))?;
    let target = std::fs::canonicalize(installer).unwrap_or_else(|_| installer.to_path_buf());
    let running = || {
        crate::processes::list().iter().any(|p| {
            p.pe_executable_path.as_deref().is_some_and(|pe| {
                std::fs::canonicalize(pe).unwrap_or_else(|_| PathBuf::from(pe)) == target
            })
        })
    };
    let step = std::time::Duration::from_secs(2);
    let started = std::time::Instant::now();
    let mut seen = false;
    let mut launcher_code: Option<Option<i32>> = None;
    loop {
        if launcher_code.is_none()
            && let Ok(Some(status)) = child.try_wait()
        {
            launcher_code = Some(status.code());
        }
        if running() {
            seen = true;
        } else if seen {
            // the launcher may stay until the wrapper's Wine stops
            std::thread::spawn(move || child.wait());
            return Ok(Some(0));
        } else if let Some(code) = launcher_code
            && started.elapsed() > std::time::Duration::from_secs(60)
        {
            // the installer never showed up
            return Ok(code);
        }
        std::thread::sleep(step);
    }
}

/// The wrapper to run the game in, making the default one when needed.
pub fn ensure_wrapper(
    key: &str,
    game: Option<&Map<String, Value>>,
    prefs: Option<&Map<String, Value>>,
) -> Result<PathBuf, String> {
    if let Some(chosen) = chosen_wrapper(game, prefs) {
        return if is_wrapper(&chosen) {
            Ok(chosen)
        } else {
            Err(format!(
                "The Sikarugir wrapper {} has no engine or prefix",
                chosen.display()
            ))
        };
    }
    let wrapper = default_wrapper();
    if is_wrapper(&wrapper) {
        return Ok(wrapper);
    }
    create_wrapper(key, &wrapper)?;
    Ok(wrapper)
}

fn progress(key: &str, message: &str) {
    log::info!("Sikarugir: {message}");
    launcher_status::report_umu(
        key,
        launcher_status::UmuStatus::Progress(Some(message.to_string())),
    );
}

fn run(command: &mut Command, what: &str) -> Result<(), String> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{what}: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{what} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn fetch_text(url: &str) -> Result<String, String> {
    let output = Command::new("/usr/bin/curl")
        .args(["-fsSL", "--max-time", "30", url])
        .output()
        .map_err(|e| format!("curl {url}: {e}"))?;
    if !output.status.success() {
        return Err(format!("Could not download {url}"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn download(url: &str, target: &Path) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let partial = target.with_extension("partial");
    run(
        Command::new("/usr/bin/curl")
            .args(["-fsSL", "--retry", "2", "-o"])
            .arg(&partial)
            .arg(url),
        &format!("Downloading {url}"),
    )?;
    std::fs::rename(&partial, target).map_err(|e| e.to_string())
}

/// The newest cached `<prefix>*.tar.xz` in the folder.
fn cached(dir: &Path, prefixes: &[&str]) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".tar.xz"))
        })
        .collect();
    found.sort();
    for prefix in prefixes {
        if let Some(path) = found.iter().rev().find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix))
        }) {
            return Some(path.clone());
        }
    }
    None
}

fn template_archive(key: &str) -> Result<PathBuf, String> {
    let dir = support_dir().join("Template");
    if let Some(path) = cached(&dir, &["Template-"]) {
        return Ok(path);
    }
    let newest = fetch_text(TEMPLATE_NEWEST)?;
    let name = newest.trim();
    if name.is_empty() {
        return Err("Sikarugir's newest Template is unknown".into());
    }
    progress(key, &format!("Downloading Sikarugir {name}"));
    let target = dir.join(format!("{name}.tar.xz"));
    download(&format!("{TEMPLATE_RELEASES}{name}.tar.xz"), &target)?;
    Ok(target)
}

fn engine_archive(key: &str) -> Result<PathBuf, String> {
    let dir = support_dir().join("Engines");
    if let Some(path) = cached(&dir, &["WS12WineSikarugir", "WS12WineCX", "WS12"]) {
        return Ok(path);
    }
    let list = fetch_text(ENGINE_LIST)?;
    let name = list
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("WS12"))
        .ok_or("Sikarugir's engine list is empty")?;
    progress(key, &format!("Downloading Sikarugir engine {name}"));
    let target = dir.join(format!("{name}.tar.xz"));
    download(&format!("{ENGINE_RELEASES}{name}.tar.xz"), &target)?;
    Ok(target)
}

/// Template + Engine -> a wrapper with a fresh prefix, the way Sikarugir
/// Creator makes one.
fn create_wrapper(key: &str, wrapper: &Path) -> Result<(), String> {
    progress(key, "Preparing the Sikarugir wrapper");
    let template = template_archive(key)?;
    let engine = engine_archive(key)?;
    let parent = wrapper.parent().ok_or("No wrappers folder")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let staging = parent.join(".hydra-wrapper");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let result = (|| {
        run(
            Command::new("/usr/bin/tar")
                .arg("-xf")
                .arg(&template)
                .arg("-C")
                .arg(&staging),
            "Extracting the Sikarugir Template",
        )?;
        let app = std::fs::read_dir(&staging)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .ok_or("The Sikarugir Template has no app")?;
        let shared = app.join("Contents").join("SharedSupport");
        run(
            Command::new("/usr/bin/tar")
                .arg("-xf")
                .arg(&engine)
                .arg("-C")
                .arg(&shared),
            "Extracting the Sikarugir engine",
        )?;
        std::fs::rename(shared.join("wswine.bundle"), shared.join("wine"))
            .map_err(|e| format!("The Sikarugir engine has no wswine.bundle: {e}"))?;
        let _ = std::fs::remove_dir_all(wrapper);
        std::fs::rename(&app, wrapper).map_err(|e| e.to_string())?;
        let _ = Command::new("/usr/bin/xattr")
            .args(["-drs", "com.apple.quarantine"])
            .arg(wrapper)
            .output();
        progress(key, "Creating the Sikarugir Wine prefix");
        run(
            &mut Command::new(wrapper.join("Contents/MacOS/wineskinlauncher"))
                .arg("WSS-wineprefixcreate")
                .stdout(Stdio::null()),
            "Creating the Wine prefix",
        )?;
        if is_wrapper(wrapper) {
            Ok(())
        } else {
            Err("The Sikarugir wrapper has no prefix".to_string())
        }
    })();
    let _ = std::fs::remove_dir_all(&staging);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(wrapper);
    }
    result
}

/// `'arg'` for the launcher's shell-like reading of "Program Flags".
fn shell_quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', r"'\''"))
}

/// A folder name from the game key.
fn link_name(key: &str) -> String {
    key.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Points the wrapper's main program at the game, with the options.
fn set_main_program(
    wrapper: &Path,
    key: &str,
    executable: &Path,
    flags: &[String],
) -> Result<(), String> {
    let folder = executable.parent().ok_or("The game has no folder")?;
    let file = executable
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("The game has no file name")?;
    let links = prefix(wrapper).join("drive_c").join("Hydra");
    std::fs::create_dir_all(&links).map_err(|e| e.to_string())?;
    let name = link_name(key);
    let link = links.join(&name);
    if std::fs::symlink_metadata(&link).is_ok() {
        std::fs::remove_file(&link).map_err(|e| e.to_string())?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(folder, &link).map_err(|e| e.to_string())?;
    let plist = wrapper.join("Contents").join("Info.plist");
    let flags = flags
        .iter()
        .map(|f| shell_quote(f))
        .collect::<Vec<_>>()
        .join(" ");
    let set = |entry: &str, value: &str| {
        run(
            Command::new("/usr/bin/plutil")
                .args(["-replace", entry, "-string", value])
                .arg(&plist),
            "Updating the wrapper's Info.plist",
        )
    };
    set("Program Name and Path", &format!("/Hydra/{name}/{file}"))?;
    set("Program Flags", &flags)
}

/// Starts the game in the wrapper: the launcher's pid.
pub fn launch(
    wrapper: &Path,
    key: &str,
    executable: &str,
    launch_options: Option<&str>,
) -> Result<u32, String> {
    let resolved = args::resolve_launch_command(executable, &[], launch_options, &[]);
    if resolved.command != executable {
        log::warn!(
            "Sikarugir launches ignore the %command% wrapper: {key} {}",
            resolved.command
        );
    }
    let flags: Vec<String> = if resolved.command == executable {
        resolved.args.clone()
    } else {
        // `wrapper %command% -flag`: the flags after the game
        resolved
            .args
            .iter()
            .skip_while(|a| a.as_str() != executable)
            .skip(1)
            .cloned()
            .collect()
    };
    if let Err(error) = crate::sikarugir_audio::install(wrapper) {
        log::warn!("The game will not follow a change of sound output: {error}");
    }
    let mut command = Command::new(launcher(wrapper));
    if flags.is_empty() {
        command.arg(executable);
    } else {
        set_main_program(wrapper, key, Path::new(executable), &flags)?;
    }
    restore_startup_environment(&mut command);
    command
        .envs(&resolved.env)
        .current_dir(
            Path::new(executable)
                .parent()
                .map_or_else(|| PathBuf::from("/"), Path::to_path_buf),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    log::info!(
        "Launching {key} in the Sikarugir wrapper {}: {executable} {flags:?}",
        wrapper.display()
    );
    crate::spawn_detached(command).map_err(|e| format!("Failed to start Sikarugir: {e}"))
}

/// Suspends the game while it is in the background, until it closes.
pub fn pause_in_background() {
    stop_background_pause();
    let mut command = Command::new("/bin/bash");
    command
        .args(["-c", PAUSE_SCRIPT, PAUSE_NAME])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Err(error) = crate::spawn_detached(command) {
        log::warn!("Sikarugir games will not pause in the background: {error}");
    }
}

/// Ends the pause script and waits for it to resume what it suspended: a
/// suspended process would outlive its wineserver.
pub fn stop_background_pause() {
    let signal = |program: &str| {
        Command::new(program)
            .args(["-f", PAUSE_NAME])
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if !signal("/usr/bin/pkill") {
        return;
    }
    for _ in 0..30 {
        if !signal("/usr/bin/pgrep") {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Stops every Wine process of the wrapper.
pub fn kill_wineserver(wrapper: &Path) {
    let _ = Command::new(wrapper.join("Contents/MacOS/wineskinlauncher"))
        .arg("WSS-wineserverkill")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The wrapper's Configure app, for the renderer and the Wine settings.
pub fn open_configure(wrapper: &Path) -> bool {
    Command::new("/usr/bin/open")
        .arg(wrapper.join("Contents").join("Configure.app"))
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_flags_for_the_launcher() {
        assert_eq!(shell_quote(r"C:\a b.txt"), r"'C:\a b.txt'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn link_names_are_plain() {
        assert_eq!(link_name("custom:abc/1 2"), "custom_abc_1_2");
    }

    #[test]
    fn the_game_wrapper_comes_first() {
        let game: Map<String, Value> =
            serde_json::from_str(r#"{"sikarugirWrapperPath":"/a.app"}"#).unwrap();
        let prefs: Map<String, Value> =
            serde_json::from_str(r#"{"sikarugirWrapperPath":"/b.app"}"#).unwrap();
        assert_eq!(
            chosen_wrapper(Some(&game), Some(&prefs)),
            Some(PathBuf::from("/a.app"))
        );
        assert_eq!(
            chosen_wrapper(None, Some(&prefs)),
            Some(PathBuf::from("/b.app"))
        );
        assert_eq!(chosen_wrapper(None, None), None);
    }
}
