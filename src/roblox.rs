//! What is known about Roblox's distributions, and the servers that host them.

use std::{
    cmp::Ordering,
    path::PathBuf,
    sync::{
        atomic::{self, AtomicBool},
        mpsc, Arc,
    },
    thread,
    time::Duration,
};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::Deserialize;

use crate::{
    http, log, logger, paths,
    settings::{DistributionState, JsonFile, PLAYER_STATE, STUDIO_STATE},
    win,
};

pub const DEFAULT_CHANNEL: &str = "production";

/// Package names, with the folder that each is extracted to.
/// Found by opening the stock bootstrapper in a hex editor.
const COMMON_PACKAGES: &[(&str, &str)] = &[
    ("Libraries.zip", ""),
    ("redist.zip", ""),
    ("shaders.zip", r"shaders\"),
    ("ssl.zip", r"ssl\"),
    ("WebView2.zip", ""),
    (WEBVIEW2_INSTALLER, r"WebView2RuntimeInstaller\"),
    ("content-avatar.zip", r"content\avatar\"),
    ("content-configs.zip", r"content\configs\"),
    ("content-fonts.zip", r"content\fonts\"),
    ("content-sky.zip", r"content\sky\"),
    ("content-sounds.zip", r"content\sounds\"),
    ("content-textures2.zip", r"content\textures\"),
    ("content-models.zip", r"content\models\"),
    ("content-textures3.zip", r"PlatformContent\pc\textures\"),
    ("content-terrain.zip", r"PlatformContent\pc\terrain\"),
    ("content-platform-fonts.zip", r"PlatformContent\pc\fonts\"),
    ("content-platform-dictionaries.zip", r"PlatformContent\pc\shared_compression_dictionaries\"),
    ("extracontent-luapackages.zip", r"ExtraContent\LuaPackages\"),
    ("extracontent-translations.zip", r"ExtraContent\translations\"),
    ("extracontent-models.zip", r"ExtraContent\models\"),
    ("extracontent-textures.zip", r"ExtraContent\textures\"),
    ("extracontent-places.zip", r"ExtraContent\places\"),
];

const PLAYER_PACKAGES: &[(&str, &str)] = &[(PLAYER_PACKAGE, "")];

const STUDIO_PACKAGES: &[(&str, &str)] = &[
    ("RobloxStudio.zip", ""),
    ("LibrariesQt5.zip", ""),
    ("content-studio_svg_textures.zip", r"content\studio_svg_textures\"),
    ("content-qt_translations.zip", r"content\qt_translations\"),
    ("content-api-docs.zip", r"content\api_docs\"),
    ("extracontent-scripts.zip", r"ExtraContent\scripts\"),
    ("studiocontent-models.zip", r"StudioContent\models\"),
    ("studiocontent-textures.zip", r"StudioContent\textures\"),
    ("BuiltInPlugins.zip", r"BuiltInPlugins\"),
    ("BuiltInStandalonePlugins.zip", r"BuiltInStandalonePlugins\"),
    ("ApplicationConfig.zip", r"ApplicationConfig\"),
    ("Plugins.zip", r"Plugins\"),
    ("Qml.zip", r"Qml\"),
    ("StudioFonts.zip", r"StudioFonts\"),
    ("RibbonConfig.zip", r"RibbonConfig\"),
];

/// Only part of Roblox Player, so it tells the two distributions apart.
pub const PLAYER_PACKAGE: &str = "RobloxApp.zip";
/// Only extracted when the WebView2 runtime is missing.
pub const WEBVIEW2_INSTALLER: &str = "WebView2RuntimeInstaller.zip";

pub struct Distribution {
    pub product_name: &'static str,
    pub binary_type: &'static str,
    pub registry_name: &'static str,
    pub process_name: &'static str,
    pub executable_name: &'static str,
    packages: &'static [(&'static str, &'static str)],
    pub state: &'static std::sync::LazyLock<JsonFile<DistributionState>>,
}

pub static PLAYER: Distribution = Distribution {
    product_name: "Roblox",
    binary_type: "WindowsPlayer",
    registry_name: "RobloxPlayer",
    process_name: "RobloxPlayerBeta",
    executable_name: "RobloxPlayerBeta.exe",
    packages: PLAYER_PACKAGES,
    state: &PLAYER_STATE,
};

pub static STUDIO: Distribution = Distribution {
    product_name: "Roblox Studio",
    binary_type: "WindowsStudio64",
    registry_name: "RobloxStudio",
    process_name: "RobloxStudioBeta",
    executable_name: "RobloxStudioBeta.exe",
    packages: STUDIO_PACKAGES,
    state: &STUDIO_STATE,
};

impl Distribution {
    pub fn version_guid(&self) -> String {
        self.state.get().version_guid
    }

    pub fn directory(&self) -> PathBuf {
        paths::versions().join(self.version_guid())
    }

    pub fn executable_path(&self) -> PathBuf {
        self.directory().join(self.executable_name)
    }

    pub fn is_installed(&self) -> bool {
        !self.version_guid().is_empty() && self.executable_path().exists()
    }

    fn packages(&self) -> impl Iterator<Item = &(&'static str, &'static str)> {
        COMMON_PACKAGES.iter().chain(self.packages)
    }

    /// The folder that a package is extracted to, relative to the version's.
    pub fn package_directory(&self, package: &str) -> Option<&'static str> {
        self.packages().find(|(name, _)| *name == package).map(|(_, directory)| *directory)
    }

    /// The package that a file comes from, with its path inside the package.
    pub fn package_of<'a>(&self, file: &'a str) -> Option<(&'static str, &'a str)> {
        self.packages()
            .filter(|(_, directory)| !directory.is_empty())
            .find_map(|(name, directory)| Some((*name, file.strip_prefix(directory)?)))
    }

    /// The version of the installed executable, such as `0.600.0.6000000`.
    pub fn installed_version(&self) -> Option<String> {
        win::product_version(&self.executable_path()).map(|v| v.replace(", ", "."))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub name: String,
    /// MD5 of the zip file. Also its name in the downloads folder.
    pub signature: String,
    pub packed_size: u64,
    pub size: u64,
}

impl Package {
    pub fn download_path(&self) -> PathBuf {
        paths::downloads().join(&self.signature)
    }
}

pub fn parse_package_manifest(text: &str) -> Result<Vec<Package>> {
    let mut lines = text.lines().map(str::trim);
    let version = lines.next().unwrap_or_default();
    ensure!(version == "v0", "Unexpected package manifest version: {version} (expected v0!)");

    let mut packages = Vec::new();
    while let (Some(name), Some(signature), Some(packed_size), Some(size)) =
        (lines.next(), lines.next(), lines.next(), lines.next())
    {
        // Roblox's own launcher and installer are listed too, but not needed
        if !name.ends_with(".zip") {
            continue;
        }
        // it becomes a file name, so make sure that it is nothing but a hash
        ensure!(
            signature.len() == 32 && signature.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid signature for {name}: {signature}"
        );
        packages.push(Package {
            name: name.into(),
            signature: signature.to_lowercase(),
            packed_size: packed_size.parse().with_context(|| format!("Invalid size for {name}"))?,
            size: size.parse().with_context(|| format!("Invalid size for {name}"))?,
        });
    }
    Ok(packages)
}

// ---- versions ----

/// Parses `1.2.3`, also with a leading `v` and trailing `+commit`.
pub fn parse_version(text: &str) -> Option<Vec<u32>> {
    let text = text.trim().trim_start_matches('v');
    let text = text.split('+').next()?;
    let parts: Option<Vec<u32>> = text.split('.').map(|p| p.trim().parse().ok()).collect();
    parts.filter(|p| p.len() >= 2)
}

pub fn compare_versions(a: &str, b: &str) -> Option<Ordering> {
    Some(parse_version(a)?.cmp(&parse_version(b)?))
}

// ---- deployment ----

/// Mirrors, with the number of seconds to give better ones a head start.
const BASE_URLS: [(&str, u64); 5] = [
    ("https://setup.rbxcdn.com", 0),
    ("https://setup-aws.rbxcdn.com", 2),
    ("https://setup-ak.rbxcdn.com", 2),
    ("https://roblox-setup.cachefly.net", 2),
    ("https://s3.amazonaws.com/setup.roblox.com", 4),
];

/// `/versionStudio` has not changed since the last MFC Studio was deployed, so
/// any other answer comes from something in between, like a captive portal.
const VERSION_STUDIO: &str = "version-012732894899482c";

/// Picks the best mirror that responds. Doubles as the connectivity check.
pub fn find_base_url() -> Result<String> {
    const IDENT: &str = "Roblox::FindBaseUrl";
    log!(IDENT, "Testing connectivity...");

    let done = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::channel();

    for (url, delay) in BASE_URLS {
        let (done, sender) = (done.clone(), sender.clone());
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(delay));
            if done.load(atomic::Ordering::Relaxed) {
                return;
            }
            log!(IDENT, "Connecting to {url}...");
            let result = http::get_text(&format!("{url}/versionStudio")).and_then(|text| {
                ensure!(
                    text.trim() == VERSION_STUDIO,
                    "versionStudio response does not match (expected \"{VERSION_STUDIO}\", got \"{text}\")"
                );
                Ok(url)
            });
            let _ = sender.send(result);
        });
    }
    drop(sender);

    let mut first_error = None;
    for result in receiver {
        match result {
            Ok(url) => {
                done.store(true, atomic::Ordering::Relaxed);
                log!(IDENT, "Got {url} as the optimal base URL");
                return Ok(url.to_string());
            }
            Err(error) => {
                logger::error(IDENT, &error);
                first_error.get_or_insert(error);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| anyhow!("All connection attempts failed.")))
}

#[derive(Clone, Debug, Deserialize)]
pub struct ClientVersion {
    pub version: String,
    #[serde(rename = "clientVersionUpload")]
    pub version_guid: String,
}

/// Gets the latest version on a channel. `Ok(None)` means that the channel does
/// not exist, or that it is not open to the public.
pub fn latest_version(binary_type: &str, channel: &str) -> Result<Option<ClientVersion>> {
    const IDENT: &str = "Roblox::LatestVersion";
    log!(IDENT, "Getting deploy info for channel {channel}");

    let is_default = channel.eq_ignore_ascii_case(DEFAULT_CHANNEL);
    let mut path = format!("/v2/client-version/{binary_type}");
    if !is_default {
        path += &format!("/channel/{channel}");
    }
    let is_bad_channel =
        |error: &anyhow::Error| !is_default && matches!(http::status_code(error), Some(401 | 403 | 404));

    let version = match http::get_json::<ClientVersion>(&format!("https://clientsettingscdn.roblox.com{path}")) {
        Ok(version) => version,
        Err(error) if is_bad_channel(&error) => return Ok(None),
        Err(error) => {
            log!(IDENT, "Failed to contact clientsettingscdn! Falling back to clientsettings...");
            logger::error(IDENT, &error);
            match http::get_json::<ClientVersion>(&format!("https://clientsettings.roblox.com{path}")) {
                Ok(version) => version,
                Err(error) if is_bad_channel(&error) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
    };
    if !is_safe_version_guid(&version.version_guid) {
        bail!("Roblox returned an invalid version: {}", version.version_guid);
    }
    Ok(Some(version))
}

/// It is used as a folder name, and can also come from the command line.
pub fn is_safe_version_guid(guid: &str) -> bool {
    !guid.is_empty() && guid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn package_url(base_url: &str, version_guid: &str, name: &str) -> String {
    format!("{base_url}/channel/common/{version_guid}-{name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn parses_package_manifest() {
        let text = format!(
            "v0\r\nRobloxApp.zip\r\n{HASH}\r\n100\r\n200\r\nssl.zip\r\n{HASH}\r\n1\r\n2\r\nRobloxPlayerInstaller.exe\r\n{HASH}\r\n5\r\n5\r\nredist.zip\r\n{HASH}\r\n3\r\n4\r\n"
        );
        let packages = parse_package_manifest(&text).unwrap();
        assert_eq!(packages.len(), 3);
        assert_eq!(packages[0].name, "RobloxApp.zip");
        assert_eq!((packages[1].packed_size, packages[1].size), (1, 2));
    }

    #[test]
    fn rejects_bad_manifests() {
        assert!(parse_package_manifest("v1\n").is_err());
        assert!(parse_package_manifest("").is_err());
        assert!(parse_package_manifest("v0\na.zip\n..\\evil\n1\n2\n").is_err());
    }

    #[test]
    fn compares_versions() {
        assert_eq!(compare_versions("v2.12.0", "2.11.3"), Some(Ordering::Greater));
        assert_eq!(compare_versions("1.0.0+abc", "1.0.0"), Some(Ordering::Equal));
        assert_eq!(compare_versions("1.9.0", "1.10.0"), Some(Ordering::Less));
        assert_eq!(compare_versions("nonsense", "1.0"), None);
        assert_eq!(parse_version("0.750.0.7502041"), Some(vec![0, 750, 0, 7502041]));
    }

    #[test]
    fn maps_files_to_packages() {
        let (name, path) = PLAYER.package_of(r"content\textures\Cursors\a.png").unwrap();
        assert_eq!((name, path), ("content-textures2.zip", r"Cursors\a.png"));
        assert!(PLAYER.package_of("dxgi.dll").is_none());
        assert!(PLAYER.package_directory("RobloxStudio.zip").is_none());
        assert_eq!(STUDIO.package_directory("Qml.zip"), Some(r"Qml\"));
    }

    #[test]
    fn version_guids_cannot_escape_the_folder() {
        assert!(is_safe_version_guid("version-70bb79661b974de9"));
        assert!(!is_safe_version_guid(r"..\x"));
        assert!(!is_safe_version_guid(""));
    }
}
