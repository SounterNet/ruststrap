//! Installing, upgrading and uninstalling Ruststrap itself.

use std::{
    cmp::Ordering,
    fs,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::Result;

use crate::{
    app::{self, ExitCode, PROJECT_NAME, PROJECT_OWNER, UNINSTALL_KEY, VERSION},
    fast_flags,
    frontend::{self, Answer, Buttons, Icon},
    launch_settings,
    locale::{t, tf},
    log, logger, paths, performance, registry, roblox,
    settings::{is_studio_installed, md5_file, PLAYER_STATE, SETTINGS, STATE, STUDIO_STATE},
    win,
};

pub fn desktop_shortcut() -> PathBuf {
    paths::desktop().join(format!("{PROJECT_NAME}.lnk"))
}

pub fn start_menu_shortcut() -> PathBuf {
    paths::start_menu().join(format!("{PROJECT_NAME}.lnk"))
}

/// Creates a shortcut to Ruststrap, unless there already is one.
pub fn create_shortcut(args: &str, shortcut: &Path) {
    if shortcut.exists() {
        return;
    }
    if let Err(error) = win::create_shortcut(&paths::application(), args, shortcut) {
        logger::error("Installer::CreateShortcut", &error);
        frontend::message_box(t("Dialog.CannotCreateShortcuts"), Icon::Warning, Buttons::Ok);
    }
}

pub struct Installer {
    pub location: String,
    pub desktop_shortcut: bool,
    pub start_menu_shortcut: bool,
    /// Only registers a location that is already set up.
    pub implicit: bool,
}

pub fn default_location() -> String {
    paths::local_app_data().join(PROJECT_NAME).display().to_string()
}

impl Default for Installer {
    fn default() -> Self {
        Self { location: default_location(), desktop_shortcut: true, start_menu_shortcut: true, implicit: false }
    }
}

/// Whether it is sensible to install to a folder.
fn is_allowed_location(location: &str, temp: &Path, profile: &Path) -> bool {
    let lower = location.to_lowercase();
    let temp = temp.display().to_string().to_lowercase();
    let is_drive_root = location.len() <= 3;
    let is_network_path = location.starts_with(r"\\");
    let is_temporary = lower.starts_with(temp.trim_end_matches('\\')) || lower.contains(r"\temp\");
    // these would be synced, or need administrator rights
    let is_special = lower.contains("onedrive") || location.contains("Program Files");
    // such as Documents and Downloads
    let is_user_folder = Path::new(location).parent().is_some_and(|parent| win::same_path(parent, profile));

    Path::new(location).is_absolute()
        && !(is_drive_root || is_network_path || is_temporary || is_special || is_user_folder)
}

impl Installer {
    pub fn existing_data_present(&self) -> bool {
        Path::new(&self.location).join("Settings.json").exists()
    }

    /// Checks the location, possibly changing it. An empty error means that the
    /// user cancelled.
    pub fn check_location(&mut self) -> Result<(), String> {
        if self.location.trim().is_empty() {
            return Err(t("Menu.InstallLocation.NotSet").into());
        }
        let temp = paths::sandbox().map_or_else(std::env::temp_dir, |root| root.join("Temp"));
        if !is_allowed_location(&self.location, &temp, &paths::user_profile()) && paths::sandbox().is_none() {
            return Err(t("Menu.InstallLocation.CantInstall").into());
        }

        let is_filled = fs::read_dir(&self.location).is_ok_and(|mut entries| entries.next().is_some());
        let has_our_name = self.location.to_lowercase().ends_with(&PROJECT_NAME.to_lowercase());
        if !self.implicit && is_filled && !has_our_name {
            let suggestion = Path::new(&self.location).join(PROJECT_NAME).display().to_string();
            match frontend::message_box_or(
                &tf("Menu.InstallLocation.NotEmpty", &[&suggestion]),
                Icon::Warning,
                Buttons::YesNoCancel,
                Answer::Yes,
            ) {
                Answer::Yes => self.location = suggestion,
                Answer::No => {}
                _ => return Err(String::new()),
            }
        }

        let test_file = Path::new(&self.location).join(format!("{PROJECT_NAME}WriteTest.txt"));
        fs::create_dir_all(&self.location)
            .and_then(|_| fs::write(&test_file, ""))
            .and_then(|_| fs::remove_file(&test_file))
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::PermissionDenied => t("Menu.InstallLocation.NoWritePerms").into(),
                _ => error.to_string(),
            })
    }

    pub fn install(&self) {
        const IDENT: &str = "Installer::Install";
        log!(IDENT, "Beginning installation to {}", self.location);

        let _ = fs::create_dir_all(&self.location);
        paths::initialize(Path::new(&self.location));
        let application = paths::application();

        if !self.implicit {
            win::clear_read_only(&application);
            if let Err(e) = fs::copy(paths::process(), &application) {
                log!(IDENT, "Could not overwrite executable: {e}");
                frontend::message_box(t("Installer.Install.CannotOverwrite"), Icon::Error, Buttons::Ok);
                app::terminate(ExitCode::InstallFailure);
            }
        }

        let path = application.display();
        let set = |name: &str, value: String| registry::write(UNINSTALL_KEY, name, value);
        set("DisplayIcon", format!("{path},0"));
        set("DisplayName", PROJECT_NAME.into());
        set("DisplayVersion", VERSION.into());
        if registry::read(UNINSTALL_KEY, "InstallDate").is_none() {
            set("InstallDate", chrono::Local::now().format("%Y%m%d").to_string());
        }
        set("InstallLocation", paths::base().display().to_string());
        set("Publisher", PROJECT_OWNER.into());
        set("ModifyPath", format!("\"{path}\" -settings"));
        set("UninstallString", format!("\"{path}\" -uninstall"));
        set("QuietUninstallString", format!("\"{path}\" -uninstall -quiet"));
        registry::write(UNINSTALL_KEY, "NoRepair", 1u32);

        // Studio is only registered once it is used
        registry::register_player();
        if is_studio_installed() {
            registry::register_studio();
        }

        if self.desktop_shortcut {
            create_shortcut("", &desktop_shortcut());
        }
        if self.start_menu_shortcut {
            create_shortcut("", &start_menu_shortcut());
        }

        // these may be left over from an earlier installation
        let chosen_locale = SETTINGS.update(|s| s.locale.clone());
        SETTINGS.load(false);
        STATE.load(false);
        fast_flags::load(false);
        if chosen_locale != "nil" {
            SETTINGS.update(|s| s.locale = chosen_locale);
        }
        SETTINGS.save();

        log!(IDENT, "Installation finished");
    }
}

/// Gives the Roblox links back to whichever launcher was there before.
/// Returns whether there was one.
fn restore_protocols() -> bool {
    if let Some(other) = registry::other_bootstrapper() {
        log!("Installer::RestoreProtocols", "Handing over to {}", other.display());
        registry::register_player_with(&other, "-player \"%1\"");
        registry::register_studio_protocol(&other, "-studio \"%1\"");
        registry::register_studio_file_class(&other, "-studio \"%1\"");
        return true;
    }

    let stock = |name: &str| registry::read(&registry::uninstall_key(name), "InstallLocation").map(PathBuf::from);
    let (player, studio) = (stock("roblox-player"), stock("roblox-studio"));
    match &player {
        Some(folder) => registry::register_player_with(&folder.join(roblox::PLAYER.executable_name), "%1"),
        None => registry::unregister_player(),
    }
    match &studio {
        Some(folder) => {
            let executable = folder.join(roblox::STUDIO.executable_name);
            registry::register_studio_protocol(&executable, "%1");
            registry::register_studio_file_class(&executable, "-ide \"%1\"");
        }
        None => registry::unregister_studio(),
    }
    player.is_some() || studio.is_some()
}

fn delete_desktop_shortcuts() -> std::io::Result<()> {
    let application = paths::application();
    for entry in fs::read_dir(paths::desktop())?.flatten() {
        let path = entry.path();
        let is_shortcut = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        if is_shortcut && win::shortcut_target(&path).is_some_and(|t| win::same_path(&t, &application)) {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

pub fn uninstall(keep_data: bool) {
    const IDENT: &str = "Installer::Uninstall";
    log!(IDENT, "Uninstalling, keeping data: {keep_data}");

    let mut running = Vec::new();
    if paths::sandbox().is_none() {
        if !PLAYER_STATE.get().version_guid.is_empty() {
            running.extend(win::processes_named(roblox::PLAYER.process_name));
        }
        if is_studio_installed() {
            running.extend(win::processes_named(roblox::STUDIO.process_name));
        }
    }
    if !running.is_empty() {
        let answer = frontend::message_box_or(
            t("Bootstrapper.Uninstall.RobloxRunning"),
            Icon::Information,
            Buttons::OkCancel,
            Answer::Ok,
        );
        if answer != Answer::Ok {
            app::terminate(ExitCode::Cancelled);
        }
        for pid in running {
            if let Err(error) = win::kill_process(pid) {
                log!(IDENT, "Failed to close process {pid}: {error}");
            }
        }
        thread::sleep(Duration::from_secs(1));
    }

    let has_other_launcher = restore_protocols();
    performance::remove_gpu_preference();

    let mut files = vec![start_menu_shortcut(), STATE.path(), PLAYER_STATE.path(), STUDIO_STATE.path()];
    let mut folders = vec![paths::versions(), paths::downloads()];
    if !keep_data {
        files.push(SETTINGS.path());
        folders.extend([paths::modifications(), paths::custom_themes(), paths::logs()]);
        // nothing else uses this folder if there is no other launcher
        if !has_other_launcher {
            folders.push(paths::roblox());
        }
    }

    if let Err(e) = delete_desktop_shortcuts() {
        log!(IDENT, "Could not delete desktop shortcuts: {e}");
    }
    for file in files.iter().filter(|f| f.exists()) {
        if let Err(e) = fs::remove_file(file) {
            log!(IDENT, "Could not delete {}: {e}", file.display());
        }
    }
    for folder in folders.iter().filter(|f| f.exists()) {
        if let Err(e) = fs::remove_dir_all(folder) {
            log!(IDENT, "Could not delete {}: {e}", folder.display());
        }
    }
    registry::delete_key(UNINSTALL_KEY);
}

/// Deletes the installed executable, and its folder if nothing else is in it.
/// This should be the last thing that happens, as a program cannot be deleted
/// while it runs: cmd does it once this process has had time to end.
pub fn delete_self(keep_data: bool) {
    let mut command = format!("/c ping -n 5 127.0.0.1 >nul & del /f /q \"{}\"", paths::application().display());
    if !keep_data {
        command += &format!(" & rmdir \"{}\"", paths::base().display());
    }
    if let Err(error) = win::run_hidden("cmd.exe", &command) {
        logger::error("Installer::DeleteSelf", &error);
    }
}

/// When this executable is not the installed one, offers to replace it.
pub fn handle_upgrade() {
    const IDENT: &str = "Installer::HandleUpgrade";
    let (process, application) = (paths::process(), paths::application());

    if !application.exists() || win::same_path(&process, &application) {
        return;
    }
    if md5_file(&process).ok() == md5_file(&application).ok() {
        return;
    }

    let automatic = launch_settings::get().upgrade.active || process.starts_with(paths::temp_updates());
    let installed = win::product_version(&application);
    let is_older = installed
        .as_deref()
        .is_some_and(|installed| roblox::compare_versions(VERSION, installed) == Some(Ordering::Less));

    if is_older && !frontend::confirm(t("InstallChecker.VersionLessThanInstalled"), Icon::Question) {
        return;
    }
    if !automatic && !frontend::confirm(t("InstallChecker.VersionDifferentThanInstalled"), Icon::Question) {
        return;
    }
    log!(IDENT, "Doing upgrade from {installed:?}");

    // the old version holds this until it has ended
    if !win::interprocess_lock("AutoUpdater", Duration::from_secs(5)).acquired() {
        log!(IDENT, "Failed to update! (Could not obtain singleton mutex)");
        return;
    }
    win::clear_read_only(&application);
    for attempt in 1..=10 {
        match fs::copy(&process, &application) {
            Ok(_) => break,
            Err(e) if attempt == 10 => {
                log!(IDENT, "Failed to update! (No write permissions after 10 tries: {e})");
                return;
            }
            Err(_) => thread::sleep(Duration::from_millis(500)),
        }
    }
    registry::write(UNINSTALL_KEY, "DisplayVersion", VERSION);

    if !automatic {
        frontend::message_box(&tf("InstallChecker.Updated", &[&VERSION]), Icon::Information, Buttons::Ok);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_go_back_to_the_previous_launcher() {
        let (_guard, root) = paths::test_sandbox();
        let command = || registry::read(r"Software\Classes\roblox-player\shell\open\command", "");

        registry::register_player();
        assert!(command().unwrap().contains("Ruststrap.exe"));

        // Corestrap goes first
        let corestrap = root.join("Corestrap");
        fs::create_dir_all(&corestrap).unwrap();
        fs::write(corestrap.join("Corestrap.exe"), "").unwrap();
        let key = registry::uninstall_key("Bloxstrap");
        registry::write(&key, "InstallLocation", corestrap.display().to_string());
        assert!(restore_protocols());
        assert_eq!(command().unwrap(), format!("\"{}\" -player \"%1\"", corestrap.join("Corestrap.exe").display()));
        registry::delete_key(&key);

        // then Roblox's own launcher
        let key = registry::uninstall_key("roblox-player");
        registry::write(&key, "InstallLocation", r"C:\Roblox");
        assert!(restore_protocols());
        assert_eq!(command().unwrap(), r#""C:\Roblox\RobloxPlayerBeta.exe" %1"#);
        registry::delete_key(&key);

        // and without any, nothing should be left behind
        assert!(!restore_protocols());
        assert_eq!(command(), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_sensible_locations_are_allowed() {
        let allowed =
            |location| is_allowed_location(location, Path::new(r"C:\Users\me\AppData\Local\Temp\"), Path::new(r"C:\Users\me"));
        assert!(allowed(r"C:\Users\me\AppData\Local\Ruststrap"));
        assert!(allowed(r"D:\Games\Ruststrap"));
        for bad in [
            r"C:\",
            r"\\server\share\Ruststrap",
            r"C:\Users\me\AppData\Local\Temp\Ruststrap",
            r"C:\Users\me\OneDrive\Games\Ruststrap",
            r"C:\Users\me\Documents",
            r"C:\Program Files\Ruststrap",
            "Ruststrap",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }
}
