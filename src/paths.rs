//! Where everything lives on disk.

use std::{
    env,
    path::{Path, PathBuf},
    sync::RwLock,
};

use windows::{
    core::GUID,
    Win32::{
        System::{Com::CoTaskMemFree, SystemInformation::GetSystemDirectoryW},
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_Programs,
            SHGetKnownFolderPath, KF_FLAG_DEFAULT,
        },
    },
};

use crate::app::PROJECT_NAME;

static BASE: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Gives a test its own sandbox. Only one can have it at a time, as the folders
/// are the same for the whole process.
#[cfg(test)]
pub fn test_sandbox() -> (std::sync::MutexGuard<'static, ()>, PathBuf) {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = env::temp_dir().join(format!("ruststrap-test-sandbox-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("base")).unwrap();
    env::set_var("RUSTSTRAP_SANDBOX", &root);
    initialize(&root.join("base"));
    (guard, root)
}

/// Debug builds can be pointed at a throwaway folder with `RUSTSTRAP_SANDBOX`.
/// Files, shortcuts and registry keys then stay inside it, so that installing
/// and uninstalling can be tried without touching the real system.
pub fn sandbox() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        env::var_os("RUSTSTRAP_SANDBOX").map(PathBuf::from)
    } else {
        None
    }
}

fn known_folder(id: &GUID, sandbox_name: &str) -> PathBuf {
    if let Some(root) = sandbox() {
        return root.join(sandbox_name);
    }
    unsafe {
        match SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) {
            Ok(path) => {
                let result = path.to_string().unwrap_or_default();
                CoTaskMemFree(Some(path.0 as _));
                result.into()
            }
            Err(_) => PathBuf::new(),
        }
    }
}

// these do not depend on the install location, so they are always safe to call

pub fn system_temp() -> PathBuf {
    sandbox().map_or_else(env::temp_dir, |root| root.join("Temp"))
}

pub fn temp() -> PathBuf {
    system_temp().join(PROJECT_NAME)
}

pub fn temp_updates() -> PathBuf {
    temp().join("Updates")
}

pub fn temp_logs() -> PathBuf {
    temp().join("Logs")
}

pub fn user_profile() -> PathBuf {
    known_folder(&FOLDERID_Profile, "")
}

pub fn local_app_data() -> PathBuf {
    known_folder(&FOLDERID_LocalAppData, "LocalAppData")
}

pub fn desktop() -> PathBuf {
    known_folder(&FOLDERID_Desktop, "Desktop")
}

pub fn start_menu() -> PathBuf {
    known_folder(&FOLDERID_Programs, "StartMenu")
}

pub fn system() -> PathBuf {
    let mut buffer = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    String::from_utf16_lossy(&buffer[..len]).into()
}

/// The executable that is running right now.
pub fn process() -> PathBuf {
    env::current_exe().unwrap_or_default()
}

/// Where the stock launcher keeps its downloads and Roblox keeps its logs.
pub fn roblox() -> PathBuf {
    local_app_data().join("Roblox")
}

pub fn initialize(base: &Path) {
    *BASE.write().unwrap() = Some(base.to_owned());
}

pub fn initialized() -> bool {
    BASE.read().unwrap().is_some()
}

pub fn base() -> PathBuf {
    BASE.read().unwrap().clone().unwrap_or_default()
}

pub fn downloads() -> PathBuf {
    base().join("Downloads")
}

pub fn logs() -> PathBuf {
    base().join("Logs")
}

pub fn versions() -> PathBuf {
    base().join("Versions")
}

pub fn modifications() -> PathBuf {
    base().join("Modifications")
}

pub fn custom_themes() -> PathBuf {
    base().join("CustomThemes")
}

pub fn application() -> PathBuf {
    base().join(format!("{PROJECT_NAME}.exe"))
}

pub fn custom_font() -> PathBuf {
    modifications().join(r"content\fonts\CustomFont.ttf")
}
