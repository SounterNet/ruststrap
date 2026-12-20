//! The JSON files that keep settings and state.
//!
//! Names and values match Corestrap's files, so an existing `Settings.json`
//! can be copied over and keeps working.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
};

use anyhow::{Context, Result};
use md5::{Digest, Md5};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    app::PROJECT_NAME,
    frontend::{self, Buttons, Icon},
    locale::{t, tf},
    log, logger, paths,
};

pub static SETTINGS: LazyLock<JsonFile<Settings>> =
    LazyLock::new(|| JsonFile::new("Settings", || paths::base().join("Settings.json")));
pub static STATE: LazyLock<JsonFile<State>> =
    LazyLock::new(|| JsonFile::new("State", || paths::base().join("State.json")));
pub static PLAYER_STATE: LazyLock<JsonFile<DistributionState>> =
    LazyLock::new(|| JsonFile::new("PlayerState", || paths::base().join("PlayerState.json")));
pub static STUDIO_STATE: LazyLock<JsonFile<DistributionState>> =
    LazyLock::new(|| JsonFile::new("StudioState", || paths::base().join("StudioState.json")));
pub static FAST_FLAGS: LazyLock<JsonFile<FlagMap>> = LazyLock::new(|| {
    JsonFile::new("FastFlagManager", || paths::modifications().join(r"ClientSettings\ClientAppSettings.json"))
});

pub fn settings() -> Settings {
    SETTINGS.get()
}

/// Declares an enum that is stored as a number, like C# does.
macro_rules! numbered_enum {
    ($name:ident { $($variant:ident),+ $(,)? } default $default:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
        }

        impl Default for $name {
            fn default() -> Self { Self::$default }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_u32(*self as u32)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let value = u32::deserialize(d)?;
                Self::ALL.get(value as usize).copied().ok_or_else(|| {
                    serde::de::Error::custom(format!("{value} is not a valid {}", stringify!($name)))
                })
            }
        }
    };
}

numbered_enum!(BootstrapperStyle {
    VistaDialog, LegacyDialog2008, LegacyDialog2011, ProgressDialog, ClassicFluentDialog,
    ByfronDialog, FluentDialog, FluentAeroDialog, CustomDialog,
} default FluentDialog);

numbered_enum!(BootstrapperIcon {
    Ruststrap, Icon2008, Icon2011, IconEarly2015, IconLate2015, Icon2017, Icon2019, Icon2022, IconCustom,
} default Ruststrap);

numbered_enum!(Theme { Default, Light, Dark } default Default);

numbered_enum!(PerformanceMode { Off, Balanced, Maximum } default Balanced);

impl BootstrapperStyle {
    /// In the order that the settings list them.
    pub const SELECTIONS: [Self; 9] = [
        Self::FluentDialog,
        Self::FluentAeroDialog,
        Self::ClassicFluentDialog,
        Self::ByfronDialog,
        Self::ProgressDialog,
        Self::LegacyDialog2011,
        Self::LegacyDialog2008,
        Self::VistaDialog,
        Self::CustomDialog,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::FluentDialog => PROJECT_NAME,
            Self::VistaDialog => t("Enums.BootstrapperStyle.VistaDialog"),
            Self::LegacyDialog2008 => t("Enums.BootstrapperStyle.LegacyDialog2008"),
            Self::LegacyDialog2011 => t("Enums.BootstrapperStyle.LegacyDialog2011"),
            Self::ProgressDialog => t("Enums.BootstrapperStyle.ProgressDialog"),
            Self::ClassicFluentDialog => t("Enums.BootstrapperStyle.ClassicFluentDialog"),
            Self::ByfronDialog => t("Enums.BootstrapperStyle.ByfronDialog"),
            Self::FluentAeroDialog => t("Enums.BootstrapperStyle.FluentAeroDialog"),
            Self::CustomDialog => t("Enums.BootstrapperStyle.CustomDialog"),
        }
    }
}

impl BootstrapperIcon {
    pub const SELECTIONS: [Self; 9] = [
        Self::Ruststrap,
        Self::Icon2022,
        Self::Icon2019,
        Self::Icon2017,
        Self::IconLate2015,
        Self::IconEarly2015,
        Self::Icon2011,
        Self::Icon2008,
        Self::IconCustom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ruststrap => PROJECT_NAME,
            Self::Icon2008 => "2008",
            Self::Icon2011 => "2011",
            Self::IconEarly2015 => t("Enums.BootstrapperIcon.IconEarly2015"),
            Self::IconLate2015 => t("Enums.BootstrapperIcon.IconLate2015"),
            Self::Icon2017 => "2017",
            Self::Icon2019 => "2019",
            Self::Icon2022 => "2022",
            Self::IconCustom => t("Common.Custom"),
        }
    }

    /// The bundled .ico file. `IconCustom` has none of its own.
    pub fn bundled(self) -> (&'static str, &'static [u8]) {
        match self {
            Self::Icon2008 => ("Icon2008.ico", include_bytes!("../assets/icons/Icon2008.ico")),
            Self::Icon2011 => ("Icon2011.ico", include_bytes!("../assets/icons/Icon2011.ico")),
            Self::IconEarly2015 => ("IconEarly2015.ico", include_bytes!("../assets/icons/IconEarly2015.ico")),
            Self::IconLate2015 => ("IconLate2015.ico", include_bytes!("../assets/icons/IconLate2015.ico")),
            Self::Icon2017 => ("Icon2017.ico", include_bytes!("../assets/icons/Icon2017.ico")),
            Self::Icon2019 => ("Icon2019.ico", include_bytes!("../assets/icons/Icon2019.ico")),
            Self::Icon2022 => ("Icon2022.ico", include_bytes!("../assets/icons/Icon2022.ico")),
            Self::Ruststrap | Self::IconCustom => {
                ("IconRuststrap.ico", include_bytes!("../assets/logo/ruststrap.ico"))
            }
        }
    }
}

impl Theme {
    pub fn name(self) -> &'static str {
        match self {
            Self::Default => t("Common.SystemDefault"),
            Self::Light => t("Enums.Theme.Light"),
            Self::Dark => t("Enums.Theme.Dark"),
        }
    }

    /// Follows the Windows app theme when set to the default.
    pub fn is_dark(self) -> bool {
        match self {
            Self::Light => false,
            Self::Dark => true,
            Self::Default => winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                .open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme"))
                .is_ok_and(|value| value == 0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct CustomIntegration {
    pub name: String,
    pub location: String,
    pub launch_args: String,
    pub auto_close: bool,
}

impl Default for CustomIntegration {
    fn default() -> Self {
        Self { name: String::new(), location: String::new(), launch_args: String::new(), auto_close: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub bootstrapper_style: BootstrapperStyle,
    pub bootstrapper_icon: BootstrapperIcon,
    pub bootstrapper_title: String,
    pub bootstrapper_icon_custom_location: String,
    pub theme: Theme,
    pub check_for_updates: bool,
    pub confirm_launches: bool,
    pub locale: String,
    pub use_fast_flag_manager: bool,
    pub performance_mode: PerformanceMode,
    pub background_updates_enabled: bool,
    pub debug_disable_version_package_cleanup: bool,
    pub selected_custom_theme: Option<String>,
    pub show_newsfeed: bool,

    pub enable_activity_tracking: bool,
    pub use_discord_rich_presence: bool,
    #[serde(rename = "HideRPCButtons")]
    pub hide_rpc_buttons: bool,
    pub show_account_on_rich_presence: bool,
    pub show_server_details: bool,
    pub show_game_in_title: bool,
    pub custom_integrations: Vec<CustomIntegration>,

    pub use_disable_app_patch: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bootstrapper_style: BootstrapperStyle::default(),
            bootstrapper_icon: BootstrapperIcon::default(),
            bootstrapper_title: PROJECT_NAME.into(),
            bootstrapper_icon_custom_location: String::new(),
            theme: Theme::default(),
            check_for_updates: true,
            confirm_launches: false,
            locale: "nil".into(),
            use_fast_flag_manager: true,
            performance_mode: PerformanceMode::default(),
            background_updates_enabled: false,
            debug_disable_version_package_cleanup: false,
            selected_custom_theme: None,
            show_newsfeed: false,
            enable_activity_tracking: true,
            use_discord_rich_presence: true,
            hide_rpc_buttons: true,
            show_account_on_rich_presence: false,
            show_server_details: false,
            show_game_in_title: true,
            custom_integrations: Vec::new(),
            use_disable_app_patch: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct State {
    #[serde(rename = "PromptWebView2Install")]
    pub prompt_webview2_install: bool,
    pub force_reinstall: bool,
    /// The executable that the graphics card preference was set for.
    pub gpu_preference_path: String,
    pub settings_window: WindowState,
}

impl Default for State {
    fn default() -> Self {
        Self {
            prompt_webview2_install: true,
            force_reinstall: false,
            gpu_preference_path: String::new(),
            settings_window: WindowState::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WindowState {
    pub width: f64,
    pub height: f64,
    pub left: f64,
    pub top: f64,
}

/// What is installed of Roblox Player or Roblox Studio.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct DistributionState {
    pub version_guid: String,
    pub package_hashes: BTreeMap<String, String>,
    /// In kilobytes.
    pub size: u64,
    pub mod_manifest: Vec<String>,
}

/// Fast flags. Values are always written as strings, but may be read as anything.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct FlagMap(pub BTreeMap<String, String>);

impl<'de> Deserialize<'de> for FlagMap {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = BTreeMap::<String, serde_json::Value>::deserialize(d)?;
        Ok(Self(raw.into_iter().filter_map(|(k, v)| Some((k, flag_text(&v)?))).collect()))
    }
}

/// A JSON value as fast flag text, with booleans spelled like C# does.
pub fn flag_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Bool(true) => Some("True".into()),
        serde_json::Value::Bool(false) => Some("False".into()),
        other => Some(other.to_string()),
    }
}

pub fn md5_hex(data: &[u8]) -> String {
    format!("{:x}", Md5::digest(data))
}

pub fn md5_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Md5::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

struct Contents<T> {
    value: T,
    loaded: bool,
    /// Hash of the file as this process last read or wrote it.
    hash: Option<String>,
}

pub struct JsonFile<T> {
    name: &'static str,
    path: fn() -> PathBuf,
    contents: Mutex<Contents<T>>,
}

impl<T: Clone + Default + Serialize + DeserializeOwned> JsonFile<T> {
    fn new(name: &'static str, path: fn() -> PathBuf) -> Self {
        Self { name, path, contents: Mutex::new(Contents { value: T::default(), loaded: false, hash: None }) }
    }

    fn lock(&self) -> MutexGuard<'_, Contents<T>> {
        self.contents.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn path(&self) -> PathBuf {
        (self.path)()
    }

    pub fn is_saved(&self) -> bool {
        self.path().exists()
    }

    fn ensure_loaded(&self) {
        // before installation there is no file to load from
        let loaded = self.lock().loaded;
        if paths::initialized() && !loaded {
            self.load(true);
        }
    }

    pub fn get(&self) -> T {
        self.ensure_loaded();
        self.lock().value.clone()
    }

    pub fn update<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
        self.ensure_loaded();
        change(&mut self.lock().value)
    }

    /// Reads the file, or goes back to the defaults if it is damaged.
    pub fn load(&self, alert: bool) {
        let ident = format!("JsonFile<{}>::Load", self.name);
        let path = self.path();
        log!(&ident, "Loading from {}...", path.display());

        if !path.exists() {
            log!(&ident, "Could not find {}", path.display());
            self.lock().loaded = true;
            return;
        }

        let parsed = fs::read(&path).context("Could not read the file").and_then(|data| {
            let text = String::from_utf8_lossy(&data);
            let value = serde_json::from_str::<T>(text.trim_start_matches('\u{feff}'))?;
            Ok((value, md5_hex(&data)))
        });

        match parsed {
            Ok((value, hash)) => {
                *self.lock() = Contents { value, loaded: true, hash: Some(hash) };
                log!(&ident, "Loaded successfully!");
            }
            Err(error) => {
                log!(&ident, "Failed to load!");
                logger::error(&ident, &error);
                self.lock().loaded = true;
                self.alert_damaged(&path, &error, alert);
                self.save();
            }
        }
    }

    fn alert_damaged(&self, path: &Path, error: &anyhow::Error, show_message: bool) {
        let mut backup = path.to_owned().into_os_string();
        backup.push(".bak");
        if let Err(e) = fs::copy(path, &backup) {
            log!("JsonFile::Load", "Failed to create backup file: {e}");
        }
        let message = match self.name {
            "Settings" => t("JsonManager.SettingsLoadFailed"),
            "FastFlagManager" => t("JsonManager.FastFlagsLoadFailed"),
            _ => return,
        };
        if show_message {
            frontend::message_box(&format!("{message}\n\n{error:#}"), Icon::Warning, Buttons::Ok);
        }
    }

    fn write(&self) -> Result<()> {
        let path = self.path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(&self.lock().value)?;
        fs::write(&path, &text)?;
        self.lock().hash = Some(md5_hex(text.as_bytes()));
        Ok(())
    }

    pub fn save(&self) {
        let ident = format!("JsonFile<{}>::Save", self.name);
        log!(&ident, "Saving to {}...", self.path().display());
        match self.write() {
            Ok(()) => log!(&ident, "Save complete!"),
            Err(error) => {
                logger::error(&ident, &error);
                let message = tf("Bootstrapper.JsonManagerSaveFailed", &[&self.name, &format!("{error:#}")]);
                frontend::message_box(&message, Icon::Warning, Buttons::Ok);
            }
        }
    }

    /// Whether another process changed the file since it was last read here.
    pub fn changed_on_disk(&self) -> bool {
        let on_disk = md5_file(&self.path()).ok();
        self.lock().hash != on_disk
    }
}

pub fn is_player_installed() -> bool {
    PLAYER_STATE.is_saved() && !PLAYER_STATE.get().version_guid.is_empty()
}

pub fn is_studio_installed() -> bool {
    STUDIO_STATE.is_saved() && !STUDIO_STATE.get().version_guid.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_corestrap_settings_file() {
        // written by System.Text.Json, with settings that this port does not have
        let json = r#"{
            "BootstrapperStyle": 5, "BootstrapperIcon": 7, "BootstrapperTitle": "Hi", "Theme": 2,
            "Locale": "th", "WPFSoftwareRender": true, "EnableAnalytics": true, "WebEnvironment": "Production",
            "SelectedCustomTheme": null, "HideRPCButtons": false,
            "CustomIntegrations": [{"Name": "a", "Location": "b", "LaunchArgs": "c", "AutoClose": false}]
        }"#;
        let settings: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.bootstrapper_style, BootstrapperStyle::ByfronDialog);
        assert_eq!(settings.bootstrapper_icon, BootstrapperIcon::Icon2022);
        assert_eq!(settings.theme, Theme::Dark);
        assert_eq!(settings.locale, "th");
        assert!(!settings.hide_rpc_buttons);
        assert!(!settings.custom_integrations[0].auto_close);
        assert!(settings.check_for_updates, "missing settings keep their default");
    }

    #[test]
    fn settings_keep_the_original_names() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        for name in ["BootstrapperStyle", "HideRPCButtons", "UseFastFlagManager", "ShowAccountOnRichPresence"] {
            assert!(json.get(name).is_some(), "{name}");
        }
        assert_eq!(json["BootstrapperStyle"], 6);
        let state = serde_json::to_value(State::default()).unwrap();
        assert_eq!(state["PromptWebView2Install"], true);
    }

    #[test]
    fn unknown_enum_values_are_an_error() {
        assert!(serde_json::from_str::<Theme>("9").is_err());
    }

    #[test]
    fn flags_accept_any_value_type() {
        let flags: FlagMap = serde_json::from_str(r#"{"A": true, "B": 3, "C": "x", "D": null}"#).unwrap();
        assert_eq!(flags.0["A"], "True");
        assert_eq!(flags.0["B"], "3");
        assert_eq!(flags.0["C"], "x");
        assert!(!flags.0.contains_key("D"));
    }
}
