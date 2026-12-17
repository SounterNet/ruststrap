//! Performance mode: things that a launcher can do to make Roblox run better.
//!
//! All of it is configuration from the outside. Nothing here reads or changes
//! the memory of the game, which its anticheat would object to.

use std::path::Path;

use crate::{
    locale::t,
    log, registry,
    settings::{settings, FlagMap, PerformanceMode, STATE},
};

const GPU_PREFERENCES: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
/// What "High performance" in the graphics settings of Windows writes.
const HIGH_PERFORMANCE_GPU: &str = "GpuPreference=2;";

/// Only flags from Roblox's allowlist, as the player ignores any others:
/// https://devforum.roblox.com/t/allowlist-for-local-client-configuration-via-fast-flags/3966569
const BALANCED: &[(&str, &str)] = &[
    ("FIntDebugForceMSAASamples", "1"),
    ("DFFlagTextureQualityOverrideEnabled", "True"),
    ("DFIntTextureQualityOverride", "1"),
    // full resolution on scaled displays, which is the opposite of what is wanted
    ("DFFlagDisableDPIScale", "False"),
    ("FIntFRMMinGrassDistance", "0"),
    ("FIntFRMMaxGrassDistance", "0"),
];

/// On top of the ones above. These are clearly visible in games.
const MAXIMUM: &[(&str, &str)] = &[
    ("DFIntTextureQualityOverride", "0"),
    // out of 21, in place of the graphics quality in the game's own settings
    ("DFIntDebugFRMQualityLevelOverride", "3"),
    ("DFFlagDebugPauseVoxelizer", "True"),
    ("FFlagDebugSkyGray", "True"),
    ("DFIntCSGLevelOfDetailSwitchingDistance", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistanceL12", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistanceL23", "0"),
    ("DFIntCSGLevelOfDetailSwitchingDistanceL34", "0"),
];

impl PerformanceMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => t("Ruststrap.Performance.Off"),
            Self::Balanced => t("Ruststrap.Performance.Balanced"),
            Self::Maximum => t("Ruststrap.Performance.Maximum"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Off => t("Ruststrap.Performance.Off.Description"),
            Self::Balanced => t("Ruststrap.Performance.Balanced.Description"),
            Self::Maximum => t("Ruststrap.Performance.Maximum.Description"),
        }
    }

    fn flags(self) -> impl Iterator<Item = &'static (&'static str, &'static str)> {
        let (balanced, maximum): (&[_], &[_]) = match self {
            Self::Off => (&[], &[]),
            Self::Balanced => (BALANCED, &[]),
            Self::Maximum => (BALANCED, MAXIMUM),
        };
        balanced.iter().chain(maximum)
    }

    /// The user's own flags with those of this mode on top. Theirs stay as they
    /// are on disk, so that turning the mode off brings everything back.
    pub fn apply_to(self, flags: &FlagMap) -> FlagMap {
        let mut flags = flags.clone();
        flags.0.extend(self.flags().map(|(name, value)| (name.to_string(), value.to_string())));
        flags
    }
}

/// Lets Windows favor the game a little when background programs are busy.
/// Anything above this could starve the rest of the system, sound included.
pub fn game_priority() -> u32 {
    const NORMAL_PRIORITY_CLASS: u32 = 0x20;
    const ABOVE_NORMAL_PRIORITY_CLASS: u32 = 0x8000;
    match settings().performance_mode {
        // has to be given, as the watcher's own low priority would be inherited
        PerformanceMode::Off => NORMAL_PRIORITY_CLASS,
        _ => ABOVE_NORMAL_PRIORITY_CLASS,
    }
}

/// Picks the fastest graphics card, for laptops that have two. Windows keeps
/// this per path, which changes with every version of Roblox.
pub fn update_gpu_preference(executable: &Path) {
    let path = executable.display().to_string();
    let ours = STATE.get().gpu_preference_path;
    let wanted = settings().performance_mode != PerformanceMode::Off;
    if wanted && ours == path {
        return;
    }
    remove_gpu_preference();
    // what the user has picked in Windows goes first
    if wanted && registry::read(GPU_PREFERENCES, &path).is_none() {
        log!("Performance::UpdateGpuPreference", "Using the fastest graphics card for {path}");
        registry::write(GPU_PREFERENCES, &path, HIGH_PERFORMANCE_GPU);
        STATE.update(|state| state.gpu_preference_path = path);
        STATE.save();
    }
}

/// Removes the preference again, but only if it is the one that was set here.
pub fn remove_gpu_preference() {
    let path = STATE.get().gpu_preference_path;
    if path.is_empty() {
        return;
    }
    if registry::read(GPU_PREFERENCES, &path).as_deref() == Some(HIGH_PERFORMANCE_GPU) {
        registry::delete_value(GPU_PREFERENCES, &path);
    }
    STATE.update(|state| state.gpu_preference_path.clear());
    STATE.save();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{paths, settings::SETTINGS};

    /// From the post linked above, as of September 29, 2025.
    const ALLOWLIST: [&str; 18] = [
        "DFIntCSGLevelOfDetailSwitchingDistance",
        "DFIntCSGLevelOfDetailSwitchingDistanceL12",
        "DFIntCSGLevelOfDetailSwitchingDistanceL23",
        "DFIntCSGLevelOfDetailSwitchingDistanceL34",
        "FFlagHandleAltEnterFullscreenManually",
        "DFFlagTextureQualityOverrideEnabled",
        "DFIntTextureQualityOverride",
        "FIntDebugForceMSAASamples",
        "DFFlagDisableDPIScale",
        "FFlagDebugGraphicsPreferD3D11",
        "FFlagDebugSkyGray",
        "DFFlagDebugPauseVoxelizer",
        "DFIntDebugFRMQualityLevelOverride",
        "FIntFRMMaxGrassDistance",
        "FIntFRMMinGrassDistance",
        "FFlagDebugGraphicsPreferVulkan",
        "FFlagDebugGraphicsPreferOpenGL",
        "FIntGrassMovementReducedMotionFactor",
    ];

    #[test]
    fn only_uses_flags_that_roblox_accepts() {
        for (name, value) in PerformanceMode::Maximum.flags() {
            assert!(ALLOWLIST.contains(name), "{name}");
            assert!(crate::fast_flags::validate(name, value).is_ok(), "{name}");
        }
    }

    #[test]
    fn modes_go_on_top_of_the_users_flags() {
        let own = FlagMap([("DFIntTextureQualityOverride", "3"), ("FFlagOwn", "True")].map(|(k, v)| (k.into(), v.into())).into());
        assert_eq!(PerformanceMode::Off.apply_to(&own), own);
        let balanced = PerformanceMode::Balanced.apply_to(&own);
        assert_eq!(balanced.0["DFIntTextureQualityOverride"], "1");
        assert_eq!(balanced.0["FFlagOwn"], "True");
        assert_eq!(PerformanceMode::Maximum.apply_to(&own).0["DFIntTextureQualityOverride"], "0");
    }

    #[test]
    fn gpu_preference_follows_the_game_and_respects_the_user() {
        let (_guard, root) = paths::test_sandbox();
        registry::delete_key(GPU_PREFERENCES);
        let read = |path: &str| registry::read(GPU_PREFERENCES, path);
        let set_mode = |mode| SETTINGS.update(|s| s.performance_mode = mode);

        set_mode(PerformanceMode::Balanced);
        update_gpu_preference(Path::new(r"C:\1.exe"));
        assert_eq!(read(r"C:\1.exe").as_deref(), Some(HIGH_PERFORMANCE_GPU));

        // a new version, for which the old entry is of no use
        update_gpu_preference(Path::new(r"C:\2.exe"));
        assert_eq!(read(r"C:\1.exe"), None);
        assert!(read(r"C:\2.exe").is_some());

        set_mode(PerformanceMode::Off);
        update_gpu_preference(Path::new(r"C:\2.exe"));
        assert_eq!(read(r"C:\2.exe"), None);

        // chosen by the user, so neither replaced nor removed
        registry::write(GPU_PREFERENCES, r"C:\3.exe", "GpuPreference=1;");
        set_mode(PerformanceMode::Maximum);
        update_gpu_preference(Path::new(r"C:\3.exe"));
        set_mode(PerformanceMode::Off);
        update_gpu_preference(Path::new(r"C:\3.exe"));
        assert_eq!(read(r"C:\3.exe").as_deref(), Some("GpuPreference=1;"));
        registry::delete_key(GPU_PREFERENCES);
        std::fs::remove_dir_all(root).unwrap();
    }
}
