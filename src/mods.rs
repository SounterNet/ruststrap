//! The mod presets and other options that change files when saving.

use std::{fs, io, path::{Path, PathBuf}};

use anyhow::{bail, Result};

use crate::{
    http, installer,
    locale::t,
    paths,
    settings::{md5_file, md5_hex, BootstrapperIcon},
    win,
};

type Files = &'static [(&'static str, &'static [u8])];

const OLD_AVATAR_BACKGROUND: Files =
    &[(r"ExtraContent\places\Mobile.rbxl", include_bytes!("../assets/mods/OldAvatarBackground.rbxl"))];

const SILENCE: &[u8] = include_bytes!("../assets/mods/sounds/Empty.mp3");
const OLD_SOUNDS: Files = &[
    (r"content\sounds\action_footsteps_plastic.mp3", include_bytes!("../assets/mods/sounds/OldWalk.mp3")),
    (r"content\sounds\action_jump.mp3", include_bytes!("../assets/mods/sounds/OldJump.mp3")),
    (r"content\sounds\action_get_up.mp3", include_bytes!("../assets/mods/sounds/OldGetUp.mp3")),
    (r"content\sounds\action_falling.mp3", SILENCE),
    (r"content\sounds\action_jump_land.mp3", SILENCE),
    (r"content\sounds\action_swim.mp3", SILENCE),
    (r"content\sounds\impact_water.mp3", SILENCE),
];

const ARROW: &str = r"content\textures\Cursors\KeyboardMouse\ArrowCursor.png";
const ARROW_FAR: &str = r"content\textures\Cursors\KeyboardMouse\ArrowFarCursor.png";
const CURSOR_2006: Files = &[
    (ARROW, include_bytes!("../assets/mods/cursor/from2006/ArrowCursor.png")),
    (ARROW_FAR, include_bytes!("../assets/mods/cursor/from2006/ArrowFarCursor.png")),
];
const CURSOR_2013: Files = &[
    (ARROW, include_bytes!("../assets/mods/cursor/from2013/ArrowCursor.png")),
    (ARROW_FAR, include_bytes!("../assets/mods/cursor/from2013/ArrowFarCursor.png")),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Default,
    From2013,
    From2006,
}

impl Cursor {
    pub const ALL: [Self; 3] = [Self::Default, Self::From2013, Self::From2006];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => t("Common.Default"),
            Self::From2006 => t("Enums.CursorType.From2006"),
            Self::From2013 => t("Enums.CursorType.From2013"),
        }
    }

    fn files(self) -> Option<Files> {
        match self {
            Self::Default => None,
            Self::From2006 => Some(CURSOR_2006),
            Self::From2013 => Some(CURSOR_2013),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Emoji {
    #[default]
    Default,
    Catmoji,
    Windows11,
    Windows10,
    Windows8,
}

impl Emoji {
    pub const ALL: [Self; 5] = [Self::Default, Self::Catmoji, Self::Windows11, Self::Windows10, Self::Windows8];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => t("Enums.EmojiType.Default"),
            Self::Catmoji => t("Enums.EmojiType.Catmoji"),
            Self::Windows11 => t("Enums.EmojiType.Windows11"),
            Self::Windows10 => t("Enums.EmojiType.Windows10"),
            Self::Windows8 => t("Enums.EmojiType.Windows8"),
        }
    }

    /// File name in the release, and MD5 hash.
    fn file(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Default => None,
            Self::Catmoji => Some(("Catmoji.ttf", "98138f398a8cde897074dd2b8d53eca0")),
            Self::Windows11 => Some(("Win1122H2SegoeUIEmoji.ttf", "d50758427673578ddf6c9edcdbf367f5")),
            Self::Windows10 => Some(("Win10April2018SegoeUIEmoji.ttf", "d8a7eecbebf9dfdf622db8ccda63aff5")),
            Self::Windows8 => Some(("Win8.1SegoeUIEmoji.ttf", "2b01c6caabbe95afc92aa63b9bf100f3")),
        }
    }
}

fn mod_path(relative: &str) -> PathBuf {
    paths::modifications().join(relative)
}

fn emoji_path() -> PathBuf {
    mod_path(r"content\fonts\TwemojiMozilla.ttf")
}

fn matches(files: Files, relative: &str, data: &[u8]) -> bool {
    debug_assert!(files.iter().any(|(path, _)| *path == relative));
    md5_file(&mod_path(relative)).is_ok_and(|hash| hash == md5_hex(data))
}

fn is_applied(files: Files) -> bool {
    files.iter().any(|(path, data)| matches(files, path, data))
}

fn write_file(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    win::clear_read_only(path);
    fs::write(path, data)
}

fn delete_file(path: &Path) -> io::Result<()> {
    if path.exists() {
        win::clear_read_only(path);
        fs::remove_file(path)?;
    }
    Ok(())
}

fn apply(files: Files) -> io::Result<()> {
    files.iter().try_for_each(|(path, data)| write_file(&mod_path(path), data))
}

/// Only removes what we put there, not a mod of the user's own.
fn remove(files: Files) -> io::Result<()> {
    files.iter().filter(|(path, data)| matches(files, path, data)).try_for_each(|(path, _)| delete_file(&mod_path(path)))
}

fn icons_folder() -> PathBuf {
    paths::base().join(t("Paths.Icons"))
}

/// Shortcuts that can be made, with their arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Desktop,
    StartMenu,
    Player,
    Studio,
    Settings,
}

impl Shortcut {
    pub const ALL: [Self; 5] = [Self::Desktop, Self::StartMenu, Self::Player, Self::Studio, Self::Settings];

    fn target(self) -> (PathBuf, &'static str) {
        let on_desktop = |name: &str| paths::desktop().join(format!("{name}.lnk"));
        match self {
            Self::Desktop => (installer::desktop_shortcut(), ""),
            Self::StartMenu => (installer::start_menu_shortcut(), ""),
            Self::Player => (on_desktop(t("LaunchMenu.LaunchRoblox")), "-player"),
            Self::Studio => (on_desktop(t("LaunchMenu.LaunchRobloxStudio")), "-studio"),
            Self::Settings => (on_desktop(t("Menu.Title")), "-settings"),
        }
    }
}

/// Everything here as the user has set it, which is compared with how things
/// are on disk to find out what to do when saving.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub old_avatar_background: bool,
    pub old_sounds: bool,
    pub cursor: Cursor,
    pub emoji: Emoji,
    /// A font to use everywhere. May be the file that is already in place.
    pub font: Option<PathBuf>,
    pub extract_icons: bool,
    /// In the order of [`Shortcut::ALL`].
    pub shortcuts: [bool; 5],
}

impl Options {
    pub fn from_disk() -> Self {
        let emoji_hash = md5_file(&emoji_path()).unwrap_or_default();
        Self {
            old_avatar_background: is_applied(OLD_AVATAR_BACKGROUND),
            old_sounds: is_applied(OLD_SOUNDS),
            cursor: Cursor::ALL
                .into_iter()
                .find(|c| c.files().is_some_and(is_applied))
                .unwrap_or_default(),
            emoji: Emoji::ALL
                .into_iter()
                .find(|e| e.file().is_some_and(|(_, hash)| hash == emoji_hash))
                .unwrap_or_default(),
            font: Some(paths::custom_font()).filter(|p| p.exists()),
            extract_icons: icons_folder().is_dir(),
            shortcuts: Shortcut::ALL.map(|s| s.target().0.exists()),
        }
    }

    /// Carries out everything that differs from `old`, except for the emoji
    /// font, which has to be downloaded: see [`apply_emoji`].
    pub fn apply(&self, old: &Self) -> Result<()> {
        for (files, new, old) in [
            (OLD_AVATAR_BACKGROUND, self.old_avatar_background, old.old_avatar_background),
            (OLD_SOUNDS, self.old_sounds, old.old_sounds),
        ] {
            if new && !old {
                apply(files)?;
            } else if old && !new {
                remove(files)?;
            }
        }
        if self.cursor != old.cursor {
            if let Some(files) = old.cursor.files() {
                remove(files)?;
            }
            if let Some(files) = self.cursor.files() {
                apply(files)?;
            }
        }
        if self.font != old.font {
            match &self.font {
                Some(font) if !win::same_path(font, &paths::custom_font()) => {
                    write_file(&paths::custom_font(), &fs::read(font)?)?;
                }
                Some(_) => {}
                None => delete_file(&paths::custom_font())?,
            }
        }
        if self.extract_icons != old.extract_icons {
            if self.extract_icons {
                for icon in BootstrapperIcon::SELECTIONS.iter().filter(|i| **i != BootstrapperIcon::IconCustom) {
                    let (name, data) = icon.bundled();
                    write_file(&icons_folder().join(name), data)?;
                }
            } else {
                fs::remove_dir_all(icons_folder())?;
            }
        }
        for (i, shortcut) in Shortcut::ALL.into_iter().enumerate() {
            let (path, args) = shortcut.target();
            if self.shortcuts[i] && !old.shortcuts[i] {
                installer::create_shortcut(args, &path);
            } else if !self.shortcuts[i] && old.shortcuts[i] {
                delete_file(&path)?;
            }
        }
        Ok(())
    }
}

/// Puts an emoji font in place, which blocks while it downloads.
pub fn apply_emoji(emoji: Emoji) -> Result<()> {
    let Some((name, hash)) = emoji.file() else {
        return Ok(delete_file(&emoji_path())?);
    };
    let url = format!("https://github.com/selvoxel/rbxcustom-fontemojis/releases/download/my-phone-is-78-percent/{name}");
    let mut data = Vec::new();
    io::copy(&mut http::download(&url)?, &mut data)?;
    if md5_hex(&data) != hash {
        bail!("{name} is not the file that was expected");
    }
    Ok(write_file(&emoji_path(), &data)?)
}

/// Checks the first bytes of a file for those of a TrueType or OpenType font.
pub fn is_font(path: &Path) -> bool {
    let mut header = [0u8; 4];
    fs::File::open(path).and_then(|mut file| io::Read::read_exact(&mut file, &mut header)).is_ok()
        && matches!(&header, [0, 1, 0, 0] | b"OTTO" | b"ttcf")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_fonts() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(is_font(&root.join("assets/fonts/Rubik-VariableFont_wght.ttf")));
        assert!(!is_font(&root.join("Cargo.toml")));
    }

    #[test]
    fn presets_can_be_applied_and_removed() {
        let (_guard, root) = paths::test_sandbox();
        let before = Options::default();
        assert_eq!(Options::from_disk(), before);

        let first = Options { old_sounds: true, cursor: Cursor::From2006, extract_icons: true, shortcuts: [true; 5], ..before.clone() };
        first.apply(&before).unwrap();
        assert_eq!(Options::from_disk(), first);

        let second = Options { old_avatar_background: true, cursor: Cursor::From2013, ..before.clone() };
        second.apply(&first).unwrap();
        assert_eq!(Options::from_disk(), second);

        // a mod of the user's own in the same place has to survive
        let own = mod_path(ARROW);
        fs::write(&own, "mine").unwrap();
        before.apply(&second).unwrap();
        assert_eq!(fs::read_to_string(&own).unwrap(), "mine");
        fs::remove_dir_all(&root).unwrap();
    }
}
