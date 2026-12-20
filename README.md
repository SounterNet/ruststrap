<p align="center">
  <img src="assets/logo/ruststrap-512.png" width="128" alt="Ruststrap logo">
</p>

# Ruststrap

An alternative Roblox launcher for Windows 10 and up. It is a Rust port of [Corestrap](https://github.com/selvoxel/corestrap) (formerly Bloxstrap), which is written in C# and WPF. The result is a single .exe of about 10 MB that does not need .NET.

> This is an unofficial port. It is not made or supported by the Corestrap team.

## Building

Install [Rust](https://rustup.rs), then run:

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1
```

This creates `dist\Ruststrap.exe`. The script works with both the MSVC and the GNU version of Rust. The GNU version does not need MinGW, as `tools/mini-dlltool` takes its place.

## Using it

Open `Ruststrap.exe` and follow the installer. From then on, Ruststrap opens the Roblox links on the website. Uninstalling it gives them back to Corestrap or Bloxstrap if you have it, or else to Roblox's own launcher.

To bring your settings over from Corestrap, copy `Settings.json` and the `Modifications` and `CustomThemes` folders to `%LOCALAPPDATA%\Ruststrap`.

## Features

- Downloads, verifies, installs and updates Roblox Player and Studio, with background updates and channels
- File mods, presets (cursors, sounds, emoji, avatar background), custom fonts, and original files restored when a mod is removed
- Performance mode
- Fast flags, with an editor and JSON import
- Activity tracking, server location, game history, Discord Rich Presence and BloxstrapRPC
- The name of the game in the title bar of the Roblox window, in place of "Roblox"
- 9 bootstrapper styles, and custom themes that use the same XML files as Corestrap, with an editor
- Installer, uninstaller, shortcuts, programs that start along with the game, and 31 languages

### Performance mode

Found under Engine Settings. Ruststrap cannot change how the Roblox engine works, but it can give it less to do:

| Mode | What it does |
| --- | --- |
| Off | Nothing |
| Balanced (default) | Simpler textures, no extra anti-aliasing, no grass. Above normal CPU priority, and the fastest graphics card on laptops that have two |
| Maximum | Also the lowest textures, short view distance, simple models, flat lighting and a gray sky. The graphics quality in the game's menu has no effect |

It only uses fast flags from [Roblox's allowlist](https://devforum.roblox.com/t/allowlist-for-local-client-configuration-via-fast-flags/3966569), which Roblox can change at any time. Your own flags are left as they are, and apply again when the mode is turned off. It does not touch the memory of the game.

How much it helps depends on the computer and the game, and has not been measured. To compare, turn on Performance Stats in Roblox's settings.

Ruststrap itself steps back while you play, in every mode:

| Memory in use by Ruststrap (working set) | 1.0.0 | 1.1.0 |
| --- | --- | --- |
| In the background | 30 MB | under 1 MB |
| After opening and closing the game history | 91 MB | 6 MB |

These were measured with a stand-in for the game and with Discord Rich Presence off. A real game keeps writing to its log, which Ruststrap reads, so expect a few MB while playing.

## Differences from Corestrap

| | Ruststrap |
| --- | --- |
| Analytics | Removed. Nothing is sent anywhere |
| Updating itself | Off, as Corestrap's releases are a different program. If you have a repository of your own, set `RUSTSTRAP_REPOSITORY=owner/name` when building |
| Message boxes | Those of Windows instead of Fluent ones |
| Custom themes | Rotation, skew, blur, opacity masks and `FontFamily` are not drawn yet |
| Arabic and Persian | Translated, but the layout is not mirrored yet |
| Migrating from old versions of Bloxstrap | Not supported |

It also fixes some problems of the original:

- `RobloxPlayerInstaller.exe` is no longer downloaded for nothing
- Uninstalling does not leave the .exe behind, and never deletes your mods if you chose to keep your data
- The program size in Windows includes Studio

## Testing

```powershell
cargo test
```

With the GNU version of Rust and no MinGW, run `build.ps1` first, then set `RUSTFLAGS=-Cdlltool=<path to mini-dlltool.exe>`. There is also a test that uses Roblox's real servers, which runs with `cargo test -- --ignored`.

Debug builds support `RUSTSTRAP_SANDBOX=<folder>`. This keeps all files, shortcuts and registry keys separate from the real ones, so that you can try installing and uninstalling safely.

Versions 1.0.0 and 1.1.0 have been used to play real games, with activity tracking and Discord Rich Presence. Performance mode, and the game's name in the title bar, have only been tested with a stand-in for the game.

## Code

| Files | Based on |
| --- | --- |
| `src/app.rs`, `launch_handler.rs`, `launch_settings.rs` | `App.xaml.cs`, `LaunchHandler.cs`, `LaunchSettings.cs` |
| `src/bootstrapper.rs` | `Bootstrapper.cs` |
| `src/roblox.rs` | `AppData/`, `RobloxInterfaces/`, `Models/Manifest/` |
| `src/installer.rs`, `registry.rs` | `Installer.cs`, `Utility/WindowsRegistry.cs` |
| `src/settings.rs`, `fast_flags.rs`, `mods.rs` | `JsonManager.cs`, `FastFlagManager.cs`, `Models/SettingTasks/` |
| `src/watcher.rs`, `activity.rs`, `discord.rs`, `tray.rs` | `Watcher.cs`, `Integrations/`, `NotifyIconWrapper.cs` |
| `src/theme_xml.rs`, `src/ui/custom_theme.rs` | `CustomDialog.*.cs` |
| `src/ui/` | `UI/` |
| `src/performance.rs`, `game_title.rs` | New: performance mode, and the game's name in the title bar |
| `src/win.rs`, `frontend.rs` | Windows API calls and message boxes |

The logo is in `assets/logo`. After changing the SVG files, run `cargo run --manifest-path tools/render-logo/Cargo.toml` to create the PNG and ICO files again.

## Credits and license

[MIT](LICENSE), like the original. The design and features are the work of pizzaboxer, Matt and everyone who contributed to Bloxstrap and Corestrap. The full list, with the translators, is on the About page of the program. The Rubik and Noto Sans Thai fonts use the SIL Open Font License.

Roblox is a trademark of Roblox Corporation, which is not involved in this project.
