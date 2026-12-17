//! Command line parsing.

use std::sync::RwLock;

use crate::log;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LaunchMode {
    #[default]
    None,
    /// Found out from the package manifest, for when only a version is given.
    Unknown,
    Player,
    Studio,
    StudioAuth,
}

impl LaunchMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Unknown => "Unknown",
            Self::Player => "Player",
            Self::Studio => "Studio",
            Self::StudioAuth => "StudioAuth",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flag {
    pub active: bool,
    pub data: Option<String>,
}

impl Flag {
    /// The text after the flag, unless it is missing or empty.
    pub fn value(&self) -> Option<&str> {
        self.data.as_deref().filter(|d| self.active && !d.is_empty())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchSettings {
    pub menu: Flag,
    pub watcher: Flag,
    /// A window of the watcher, see `watcher::ViewWindow`.
    pub view: Flag,
    pub background_updater: Flag,
    pub quiet: Flag,
    pub uninstall: Flag,
    pub no_launch: Flag,
    pub test_mode: Flag,
    pub upgrade: Flag,
    pub player: Flag,
    pub studio: Flag,
    pub version: Flag,
    pub channel: Flag,
    pub force: Flag,

    pub roblox_mode: LaunchMode,
    pub roblox_args: String,
    /// The arguments as they were given.
    pub args: Vec<String>,
}

static CURRENT: RwLock<Option<LaunchSettings>> = RwLock::new(None);

pub fn get() -> LaunchSettings {
    CURRENT.read().unwrap().clone().unwrap_or_default()
}

pub fn set(settings: LaunchSettings) {
    *CURRENT.write().unwrap() = Some(settings);
}

pub fn update(change: impl FnOnce(&mut LaunchSettings)) {
    change(CURRENT.write().unwrap().get_or_insert_with(Default::default));
}

impl LaunchSettings {
    fn flag_mut(&mut self, name: &str) -> Option<&mut Flag> {
        Some(match name {
            "preferences" | "menu" | "settings" => &mut self.menu,
            "watcher" => &mut self.watcher,
            "view" => &mut self.view,
            "backgroundupdater" => &mut self.background_updater,
            "quiet" => &mut self.quiet,
            "uninstall" => &mut self.uninstall,
            "nolaunch" => &mut self.no_launch,
            "testmode" => &mut self.test_mode,
            "upgrade" => &mut self.upgrade,
            "player" => &mut self.player,
            "studio" => &mut self.studio,
            "version" => &mut self.version,
            "channel" => &mut self.channel,
            "force" => &mut self.force,
            _ => return None,
        })
    }

    pub fn parse(args: Vec<String>) -> Self {
        const IDENT: &str = "LaunchSettings::Parse";
        let mut settings = Self { args: args.clone(), ..Default::default() };
        let mut rest = args.as_slice();

        // Roblox links and version hashes are recognized without a flag
        if let Some(first) = args.first() {
            let lower = first.to_lowercase();
            if lower.starts_with("roblox:") || lower.starts_with("roblox-player:") {
                log!(IDENT, "Got Roblox player argument");
                settings.roblox_mode = LaunchMode::Player;
                settings.roblox_args = first.clone();
                rest = &args[1..];
            } else if first.starts_with("version-") {
                log!(IDENT, "Got version argument");
                settings.version = Flag { active: true, data: Some(first.clone()) };
                rest = &args[1..];
            }
        }

        let mut iter = rest.iter().peekable();
        while let Some(arg) = iter.next() {
            let Some(name) = arg.strip_prefix('-') else {
                log!(IDENT, "Invalid argument: {arg}");
                continue;
            };
            let Some(flag) = settings.flag_mut(name) else {
                log!(IDENT, "Unknown argument: {name}");
                continue;
            };
            if flag.active {
                log!(IDENT, "Tried to set {name} flag twice");
                continue;
            }
            flag.active = true;
            flag.data = iter.next_if(|next| !next.starts_with('-')).cloned();
            log!(IDENT, "Identifier '{name}' is active");
        }

        if settings.version.active {
            settings.roblox_mode = LaunchMode::Unknown;
        }
        if settings.player.active {
            settings.roblox_mode = LaunchMode::Player;
            if let Some(data) = settings.player.value() {
                settings.roblox_args = data.to_string();
            }
        } else if settings.studio.active {
            settings.parse_studio();
        }
        settings
    }

    fn parse_studio(&mut self) {
        self.roblox_mode = LaunchMode::Studio;
        let Some(data) = self.studio.value().map(str::to_string) else { return };
        if data.starts_with("roblox-studio:") {
            self.roblox_args = data;
        } else if data.starts_with("roblox-studio-auth:") {
            self.roblox_mode = LaunchMode::StudioAuth;
            self.roblox_args = data;
        } else {
            // most likely the path of a place file
            self.roblox_args = format!("-task EditFile -localPlaceFile \"{data}\"");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> LaunchSettings {
        LaunchSettings::parse(args.iter().map(|a| a.to_string()).collect())
    }

    #[test]
    fn bare_link_launches_the_player() {
        let settings = parse(&["roblox-player:1+launchmode:play"]);
        assert_eq!(settings.roblox_mode, LaunchMode::Player);
        assert_eq!(settings.roblox_args, "roblox-player:1+launchmode:play");
        assert_eq!(parse(&["ROBLOX://x"]).roblox_mode, LaunchMode::Player);
    }

    #[test]
    fn flags_take_the_next_word_as_data() {
        let settings = parse(&["-player", "roblox://x", "-quiet", "-channel", "zbeta"]);
        assert_eq!(settings.roblox_args, "roblox://x");
        assert!(settings.quiet.active);
        assert_eq!(settings.quiet.data, None);
        assert_eq!(settings.channel.value(), Some("zbeta"));
    }

    #[test]
    fn aliases_and_unknown_flags() {
        for name in ["-preferences", "-menu", "-settings"] {
            assert!(parse(&[name]).menu.active);
        }
        assert_eq!(parse(&["-nonsense", "stray"]).roblox_mode, LaunchMode::None);
    }

    #[test]
    fn studio_arguments() {
        assert_eq!(parse(&["-studio", "roblox-studio:1+x"]).roblox_mode, LaunchMode::Studio);
        assert_eq!(parse(&["-studio", "roblox-studio-auth:x"]).roblox_mode, LaunchMode::StudioAuth);
        let place = parse(&["-studio", r"C:\my place.rbxl"]);
        assert_eq!(place.roblox_args, "-task EditFile -localPlaceFile \"C:\\my place.rbxl\"");
    }

    #[test]
    fn version_needs_the_mode_to_be_found_out() {
        assert_eq!(parse(&["version-abc"]).roblox_mode, LaunchMode::Unknown);
        assert_eq!(parse(&["-version", "version-abc", "-player"]).roblox_mode, LaunchMode::Player);
    }
}
