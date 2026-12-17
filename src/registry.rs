//! Everything that is written to the Windows registry.

use std::{io::ErrorKind, path::Path};

use winreg::{
    enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
    types::ToRegValue,
    RegKey,
};

use crate::{
    app::{self, ExitCode},
    frontend::{self, Buttons, Icon},
    locale::t,
    log, paths, win,
};

pub const COMPAT_FLAGS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const PLACE_CLASS: &str = "Roblox.Place";

pub fn uninstall_key(name: &str) -> String {
    format!(r"{UNINSTALL}\{name}")
}

/// See [`paths::sandbox`].
fn real_path(path: &str) -> String {
    match paths::sandbox() {
        Some(_) => format!(r"Software\RuststrapSandbox\{path}"),
        None => path.to_string(),
    }
}

pub fn read(path: &str, name: &str) -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(real_path(path)).ok()?.get_value(name).ok()
}

pub fn exists(path: &str) -> bool {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(real_path(path)).is_ok()
}

pub fn exists_for_machine(path: &str) -> bool {
    RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path).is_ok()
}

/// Without access to the registry nothing can work, so this ends the process.
fn check(result: std::io::Result<()>) {
    match result {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            frontend::message_box(t("Dialog.RegistryWriteError"), Icon::Error, Buttons::Ok);
            app::terminate(ExitCode::InstallFailure);
        }
        Err(e) => log!("Registry", "Could not change the registry: {e}"),
        Ok(()) => {}
    }
}

pub fn write(path: &str, name: &str, value: impl ToRegValue + std::fmt::Display) {
    log!("Registry::Write", "Writing '{value}' to {path}\\{name}");
    let result = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(real_path(path))
        .and_then(|(key, _)| key.set_value(name, &value));
    check(result);
}

/// Leaves the value alone if it is already right, to not bother antiviruses.
fn write_if_different(path: &str, name: &str, value: &str) {
    if read(path, name).as_deref() != Some(value) {
        write(path, name, value);
    }
}

pub fn delete_value(path: &str, name: &str) {
    log!("Registry::DeleteValue", "Deleting {path}\\{name}");
    let result = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(real_path(path))
        .and_then(|(key, _)| key.delete_value(name));
    check(result);
}

pub fn delete_key(path: &str) {
    if exists(path) {
        check(RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(real_path(path)));
    }
}

fn register_protocol(key: &str, handler: &Path, parameter: &str) {
    let class = format!(r"Software\Classes\{key}");
    let command = format!("\"{}\" {parameter}", handler.display());

    if read(&class, "").is_none() {
        write(&class, "", "URL: Roblox Protocol");
        write(&class, "URL Protocol", "");
    }
    if read(&format!(r"{class}\shell\open\command"), "").as_deref() != Some(&command) {
        write(&format!(r"{class}\DefaultIcon"), "", handler.display().to_string());
        write(&format!(r"{class}\shell\open\command"), "", command);
    }
}

/// Makes `handler` open the links that the Roblox website uses to start games.
pub fn register_player_with(handler: &Path, parameter: &str) {
    register_protocol("roblox", handler, parameter);
    register_protocol("roblox-player", handler, parameter);
}

pub fn register_player() {
    register_player_with(&paths::application(), "-player \"%1\"");
}

pub fn register_studio_protocol(handler: &Path, parameter: &str) {
    register_protocol("roblox-studio", handler, parameter);
    register_protocol("roblox-studio-auth", handler, parameter);
}

/// Registers the class that place files belong to.
pub fn register_studio_file_class(handler: &Path, parameter: &str) {
    let class = format!(r"Software\Classes\{PLACE_CLASS}");
    let handler = handler.display();
    write_if_different(&class, "", "Roblox Place");
    write_if_different(&format!(r"{class}\shell\Open"), "", "Open");
    write_if_different(&format!(r"{class}\shell\Open\command"), "", &format!("\"{handler}\" {parameter}"));
    write_if_different(&format!(r"{class}\DefaultIcon"), "", &format!("{handler},0"));
}

pub fn register_studio() {
    let application = paths::application();
    register_studio_protocol(&application, "-studio \"%1\"");
    register_studio_file_class(&application, "-studio \"%1\"");
    for extension in [".rbxl", ".rbxlx"] {
        let class = format!(r"Software\Classes\{extension}");
        let _ = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(real_path(&format!(r"{class}\{PLACE_CLASS}\ShellNew")));
        write_if_different(&class, "", PLACE_CLASS);
    }
}

fn unregister(classes: &[&str]) {
    for class in classes {
        delete_key(&format!(r"Software\Classes\{class}"));
    }
}

pub fn unregister_player() {
    unregister(&["roblox", "roblox-player"]);
}

pub fn unregister_studio() {
    unregister(&["roblox-studio", "roblox-studio-auth", PLACE_CLASS, ".rbxl", ".rbxlx"]);
}

/// Whether the user ticked "Run this program as an administrator".
pub fn runs_as_admin(executable: &Path) -> bool {
    let name = executable.display().to_string();
    let for_machine = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(COMPAT_FLAGS)
        .and_then(|key| key.get_value::<String, _>(&name))
        .ok();
    [read(COMPAT_FLAGS, &name), for_machine]
        .into_iter()
        .flatten()
        .any(|flags| flags.to_uppercase().contains("RUNASADMIN"))
}

/// The executable of the original Corestrap (or Bloxstrap), if it is installed.
pub fn other_bootstrapper() -> Option<std::path::PathBuf> {
    let location = read(&uninstall_key("Bloxstrap"), "InstallLocation")?;
    ["Corestrap.exe", "Bloxstrap.exe"]
        .iter()
        .map(|name| Path::new(&location).join(name))
        .find(|path| path.exists() && !win::same_path(path, &paths::application()))
}
