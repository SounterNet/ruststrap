//! Startup, and facts about the program itself.

use std::{fs, path::{Path, PathBuf}};

use crate::{
    fast_flags,
    frontend::{self, Buttons, Icon},
    installer::{self, Installer},
    launch_handler,
    launch_settings::{self, LaunchSettings},
    locale::{self, t},
    log, logger, paths, registry,
    settings::{SETTINGS, STATE},
    win,
};

pub const PROJECT_NAME: &str = "Ruststrap";
pub const PROJECT_OWNER: &str = "Ruststrap";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Ruststrap";

/// The GitHub repository to look for updates in, as `owner/name`. Set it with
/// the `RUSTSTRAP_REPOSITORY` environment variable when building. Without it
/// there is no update check, as Corestrap's releases are a different program.
pub const RELEASE_REPOSITORY: Option<&str> = option_env!("RUSTSTRAP_REPOSITORY");

#[derive(Clone, Copy, Debug)]
pub enum ExitCode {
    Success = 0,
    InvalidFunction = 1,
    FileNotFound = 2,
    Cancelled = 1223,
    InstallUserExit = 1602,
    InstallFailure = 1603,
}

pub fn terminate(code: ExitCode) -> ! {
    log!("App::Terminate", "Terminating with exit code {} ({code:?})", code as i32);
    std::process::exit(code as i32)
}

pub fn assert_windows_version() {
    if win::windows_version().is_ok_and(|(major, _)| major < 10) {
        frontend::message_box(t("App.OSDeprecation.Win7_81"), Icon::Error, Buttons::Ok);
        terminate(ExitCode::InvalidFunction);
    }
}

/// Finds where Ruststrap is installed. The second value is whether the registry
/// has to be updated, because the folder is not where it says.
fn find_installation() -> Option<(PathBuf, bool)> {
    if let Some(location) = registry::read(UNINSTALL_KEY, "InstallLocation") {
        let path = PathBuf::from(&location);
        if path.is_dir() {
            return Some((path, false));
        }
        // the user's folder may have been renamed
        let pattern = regex::Regex::new(r"(?i)^[a-z]:\\Users\\[^\\]+").unwrap();
        if let Some(old_profile) = pattern.find(&location) {
            let rest = location[old_profile.end()..].trim_start_matches('\\');
            let path = paths::user_profile().join(rest);
            if path.is_dir() {
                return Some((path, true));
            }
        }
    }

    // a folder with only these files is an installation that was copied over
    let folder = paths::process().parent()?.to_owned();
    let names: Vec<String> =
        fs::read_dir(&folder).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let is_portable = names.len() <= 3 && ["Settings.json", "State.json"].iter().all(|n| names.iter().any(|f| f == n));
    is_portable.then_some((folder, true))
}

fn fix_installation(location: &Path) -> bool {
    let mut installer = Installer {
        location: location.display().to_string(),
        implicit: true,
        ..Default::default()
    };
    if installer.check_location().is_err() {
        return false;
    }
    log!("App::FixInstallation", "Changing install location to '{}'", location.display());
    installer.install();
    true
}

pub fn run() {
    const IDENT: &str = "App::Run";
    locale::set("nil");
    log!(IDENT, "Starting {PROJECT_NAME} v{VERSION}");
    if let Ok((major, build)) = win::windows_version() {
        log!(IDENT, "Windows {major}, build {build}");
    }
    log!(IDENT, "Loaded from {}", paths::process().display());

    launch_settings::set(LaunchSettings::parse(std::env::args().skip(1).collect()));

    let location = find_installation()
        .filter(|(location, needs_fix)| !needs_fix || fix_installation(location))
        .map(|(location, _)| location);

    let Some(location) = location else {
        logger::initialize(true);
        log!(IDENT, "Not installed, launching the installer");
        assert_windows_version();
        launch_handler::launch_installer();
        return;
    };

    paths::initialize(&location);
    let (process, application) = (paths::process(), paths::application());
    if !win::same_path(&process, &application) && !application.exists() {
        log!(IDENT, "Copying to install directory");
        let _ = fs::copy(&process, &application);
    }

    let launch = launch_settings::get();
    let uninstalling = launch.uninstall.active;
    // windows of the watcher are part of it, and not worth a log file each
    if !launch.view.active {
        logger::initialize(uninstalling);
    }
    if !logger::initialized() && !logger::no_write_mode() && !launch.view.active {
        // log files are named after the second, so this is the same click twice
        log!(IDENT, "Possible duplicate launch detected, terminating.");
        terminate(ExitCode::Success);
    }

    SETTINGS.load(true);
    STATE.load(true);
    fast_flags::load(true);

    let language = SETTINGS.get().locale;
    if !locale::is_supported(&language) {
        SETTINGS.update(|s| s.locale = "nil".into());
        SETTINGS.save();
    }
    locale::set(&language);

    if !uninstalling && !launch.watcher.active && !launch.view.active {
        installer::handle_upgrade();
    }
    launch_handler::process_arguments();
}
