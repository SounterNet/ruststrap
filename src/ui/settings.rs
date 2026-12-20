//! The settings window.

use std::{
    fs,
    io::Write,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Area, CentralPanel, Frame, Id, Label, Layout, Margin, Order, Panel, RichText,
    ScrollArea, Sense, Stroke, TextEdit, TextureHandle, Ui, ViewportCommand,
};

use crate::{
    app::PROJECT_NAME,
    fast_flags,
    frontend::{self, Buttons, Icon, HELP_URL},
    launch_settings,
    locale::{self, t, tf},
    logger,
    mods::{self, Cursor, Emoji, Options},
    paths,
    roblox::PLAYER,
    settings::{
        is_player_installed, is_studio_installed, BootstrapperIcon, BootstrapperStyle, CustomIntegration, FlagMap,
        PerformanceMode, Settings, State, Theme, WindowState, FAST_FLAGS, SETTINGS, STATE,
    },
    win,
};

use super::{
    about::About,
    action_card, apply_theme, button, card_frame, combo, glyph, markdown, navigation_item, option_card, palette,
    secondary, section, text_input, title, toggle_card,
    bootstrapper::{Look, Preview},
    theme_editor::{self, AddDialog, AddResult, Editor},
    toggle, ButtonKind, FluentButton, Window,
};

const WIKI: &str = "https://corestrap.app/wiki";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Integrations,
    Behaviour,
    Mods,
    FastFlags,
    FastFlagEditor,
    Appearance,
    ThemeEditor,
    Shortcuts,
    Ruststrap,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Integrations => t("Menu.Integrations.Title"),
            Self::Behaviour => t("Menu.Behaviour.Title"),
            Self::Mods => t("Menu.Mods.Title"),
            Self::FastFlags => t("Menu.FastFlags.Title"),
            Self::FastFlagEditor => t("Menu.FastFlagEditor.Title"),
            Self::Appearance | Self::ThemeEditor => t("Menu.Appearance.Title"),
            Self::Shortcuts => t("Common.Shortcuts"),
            Self::Ruststrap => PROJECT_NAME,
        }
    }
}

struct Toast {
    title: &'static str,
    message: &'static str,
    until: Instant,
    success: bool,
}

struct AddFlagDialog {
    importing: bool,
    name: String,
    value: String,
    json: String,
    error: String,
}

#[derive(Default)]
struct FlagEditor {
    search: String,
    show_presets: bool,
    selected: Vec<String>,
    /// The flag that is being edited, whether that is its name, and the text.
    editing: Option<(String, bool, String)>,
    add: Option<AddFlagDialog>,
}

struct SettingsWindow {
    page: Page,
    /// Edited here, and only written to disk when saving.
    settings: Settings,
    state: State,
    options: Options,
    saved_options: Options,
    flags_before_reset: Option<FlagMap>,
    has_studio: bool,
    is_roblox_missing: bool,

    selected_integration: Option<usize>,
    flag_editor: FlagEditor,
    themes: Vec<String>,
    theme_name: String,
    add_theme: Option<AddDialog>,
    theme_editor: Option<Editor>,
    preview: Preview,
    icons: Vec<(BootstrapperIcon, Option<TextureHandle>)>,
    export_config: bool,
    export_logs: bool,
    all_fonts_loaded: bool,

    about: About,
    toast: Option<Toast>,
    window: WindowState,
}

/// Shows the settings until they are closed.
pub fn show(already_running: bool) {
    let saved = STATE.get().settings_window;
    let (width, height) = (saved.width as f32, saved.height as f32);
    let size = if width >= 900.0 && height >= 400.0 { vec2(width, height) } else { vec2(1000.0, 620.0) };
    let mut builder = super::window_builder(t("Menu.Title"), size)
        .with_min_inner_size(vec2(900.0, 480.0))
        .with_clamp_size_to_monitor_size(true);
    if saved.left > 0.0 && saved.top > 0.0 && is_on_screen(saved.left, saved.top) {
        builder = builder.with_position(pos2(saved.left as f32, saved.top as f32));
    }

    super::run_required(builder, |context| {
        let icons = BootstrapperIcon::SELECTIONS
            .into_iter()
            .map(|icon| (icon, super::load_texture(&context.egui_ctx, icon.bundled().0, icon.bundled().1)))
            .collect();
        let settings = SETTINGS.get();
        let options = Options::from_disk();
        SettingsWindow {
            page: Page::Integrations,
            theme_name: settings.selected_custom_theme.clone().unwrap_or_default(),
            selected_integration: (!settings.custom_integrations.is_empty()).then_some(0),
            settings,
            state: STATE.get(),
            saved_options: options.clone(),
            options,
            flags_before_reset: None,
            has_studio: is_studio_installed(),
            is_roblox_missing: !is_player_installed() && !is_studio_installed(),
            flag_editor: FlagEditor::default(),
            themes: theme_editor::list(),
            add_theme: None,
            theme_editor: None,
            preview: Preview::default(),
            icons,
            export_config: true,
            export_logs: true,
            all_fonts_loaded: false,
            about: About::default(),
            toast: already_running.then(|| Toast {
                title: t("Menu.AlreadyRunning.Title"),
                message: t("Menu.AlreadyRunning.Caption"),
                until: Instant::now() + Duration::from_secs(10),
                success: false,
            }),
            window: saved,
        }
    });
}

/// Monitors can have been removed since the position was saved.
fn is_on_screen(left: f64, top: f64) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN};
    let (width, height) = unsafe { (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) };
    left < width as f64 - 100.0 && top < height as f64 - 100.0
}

impl Window for SettingsWindow {
    fn ui(&mut self, ui: &mut Ui) {
        self.handle_close(ui);
        self.remember_position(ui);

        let colors = palette(ui);
        let background = Frame::new().fill(colors.background);
        Panel::bottom("status").frame(background.inner_margin(Margin::symmetric(16, 10))).show(ui, |ui| self.status_bar(ui));
        Panel::left("navigation")
            .exact_size(220.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(background.inner_margin(Margin::same(12)))
            .show(ui, |ui| self.navigation(ui));
        let frame = background.inner_margin(Margin { left: 12, right: 4, top: 12, bottom: 0 });
        CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.label(title(self.page.title(), 28.0));
            ui.add_space(4.0);
            match self.page {
                Page::ThemeEditor => self.theme_editor_page(ui),
                Page::FastFlagEditor => self.flag_editor_page(ui),
                _ => {
                    ScrollArea::vertical().id_salt(self.page as usize).auto_shrink(false).show(ui, |ui| {
                        // keeps cards clear of the scroll bar
                        Frame::new().inner_margin(Margin { right: 14, bottom: 14, ..Default::default() }).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            self.page_contents(ui);
                        });
                    });
                }
            }
        });

        self.show_toast(ui);
        self.preview.show(ui.ctx());
        self.about.show(ui.ctx());
    }
}

impl SettingsWindow {
    fn page_contents(&mut self, ui: &mut Ui) {
        match self.page {
            Page::Integrations => self.integrations(ui),
            Page::Behaviour => self.behaviour(ui),
            Page::Mods => self.mods(ui),
            Page::FastFlags => self.fast_flags(ui),
            Page::Appearance => self.appearance(ui),
            Page::Shortcuts => self.shortcuts(ui),
            Page::Ruststrap => self.ruststrap(ui),
            Page::FastFlagEditor | Page::ThemeEditor => {}
        }
    }

    // ---- window ----

    fn has_unsaved_changes(&self) -> bool {
        fast_flags::changed() || self.options != self.saved_options || self.settings != SETTINGS.get()
    }

    fn handle_close(&mut self, ui: &Ui) {
        if !ui.input(|i| i.viewport().close_requested()) {
            return;
        }
        let editor_closes = self.theme_editor.as_mut().is_none_or(Editor::confirm_close);
        let closes = editor_closes
            && (!self.has_unsaved_changes() || frontend::confirm(t("Menu.UnsavedChanges"), Icon::Warning));
        if !closes {
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
            return;
        }
        self.theme_editor = None;
        STATE.update(|state| state.settings_window = self.window);
        STATE.save();
    }

    fn remember_position(&mut self, ui: &Ui) {
        ui.input(|i| {
            let viewport = i.viewport();
            if viewport.maximized == Some(true) || viewport.minimized == Some(true) {
                return;
            }
            if let (Some(inner), Some(outer)) = (viewport.inner_rect, viewport.outer_rect) {
                self.window = WindowState {
                    width: inner.width() as f64,
                    height: inner.height() as f64,
                    left: outer.left() as f64,
                    top: outer.top() as f64,
                };
            }
        });
    }

    fn navigation(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 4.0;
        let mut target = None;
        for (page, icon) in [
            (Page::Integrations, glyph::ADD),
            (Page::Behaviour, glyph::GAME),
            (Page::Mods, glyph::WRENCH),
            (Page::FastFlags, glyph::FLAG),
            (Page::Appearance, glyph::BRUSH),
            (Page::Shortcuts, glyph::SHORTCUT),
        ] {
            let selected = match self.page {
                Page::FastFlagEditor => page == Page::FastFlags,
                Page::ThemeEditor => page == Page::Appearance,
                current => current == page,
            };
            if navigation_item(ui, icon, page.title(), selected).clicked() {
                target = Some(page);
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            if navigation_item(ui, glyph::HELP, t("Menu.About.Title"), false).clicked() {
                self.about.open();
            }
            if navigation_item(ui, glyph::SETTINGS, PROJECT_NAME, self.page == Page::Ruststrap).clicked() {
                target = Some(Page::Ruststrap);
            }
        });
        if let Some(page) = target {
            if self.theme_editor.as_mut().is_none_or(Editor::confirm_close) {
                self.theme_editor = None;
                self.page = page;
            }
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let mut test_mode = launch_settings::get().test_mode.active;
            if toggle(ui, &mut test_mode).changed()
                && (!test_mode || frontend::confirm(t("Menu.TestMode.Prompt"), Icon::Information))
            {
                launch_settings::update(|launch| launch.test_mode.active = test_mode);
            }
            ui.label(t("Menu.TestMode"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, t("Common.Close")).clicked() {
                    super::close_window(ui);
                }
                if ui.add(FluentButton::new(t("Menu.Save")).kind(ButtonKind::Accent)).clicked() {
                    self.save();
                }
            });
        });
    }

    fn save(&mut self) {
        const IDENT: &str = "Ui::SaveSettings";
        SETTINGS.update(|settings| *settings = self.settings.clone());
        SETTINGS.save();
        STATE.update(|state| *state = self.state.clone());
        STATE.save();
        fast_flags::save();

        if let Err(error) = self.options.apply(&self.saved_options) {
            logger::error(IDENT, &error);
            frontend::message_box(&format!("{error:#}"), Icon::Error, Buttons::Ok);
        }
        if self.options.emoji != self.saved_options.emoji {
            let emoji = self.options.emoji;
            // the window should not freeze while this downloads
            thread::spawn(move || {
                if let Err(error) = mods::apply_emoji(emoji) {
                    logger::error(IDENT, &error);
                    let message = format!(
                        "{}\n\n{}",
                        t("Menu.Mods.Presets.EmojiType.Error"),
                        t("Dialog.Connectivity.TryAgainLater")
                    );
                    let title = tf("Dialog.Connectivity.UnableToConnect", &[&"GitHub"]);
                    frontend::connectivity_dialog(&title, &message, Icon::Warning, &error);
                }
            });
        }
        let emoji = self.options.emoji;
        self.options = Options { emoji, ..Options::from_disk() };
        self.saved_options = self.options.clone();

        self.toast = Some(Toast {
            title: t("Menu.SettingsSaved.Title"),
            message: t("Menu.SettingsSaved.Message"),
            until: Instant::now() + Duration::from_secs(3),
            success: true,
        });
    }

    fn show_toast(&mut self, ui: &Ui) {
        let Some(toast) = &self.toast else { return };
        let left = toast.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.toast = None;
            return;
        }
        ui.ctx().request_repaint_after(left);
        let colors = palette(ui);
        let mut close = false;
        Area::new(Id::unique("toast")).order(Order::Foreground).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -72.0)).show(
            ui.ctx(),
            |ui| {
                let fill = if toast.success { colors.success } else { colors.card_hover };
                card_frame(ui).fill(fill).shadow(ui.visuals().popup_shadow).show(ui, |ui| {
                    ui.set_width(460.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(400.0);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(title(toast.title, 14.0));
                            ui.add(Label::new(toast.message).wrap());
                        });
                        let icon = Label::new(super::icon_text(glyph::CLOSE, 11.0)).sense(Sense::click());
                        close = ui.add(icon).clicked();
                    });
                });
            },
        );
        if close {
            self.toast = None;
        }
    }

    // ---- integrations ----

    fn integrations(&mut self, ui: &mut Ui) {
        let settings = &mut self.settings;
        secondary(ui, t("Menu.Integrations.Description"));
        section(ui, t("Menu.Integrations.ActivityTracking"));
        let changed = toggle_card(
            ui,
            t("Menu.Integrations.EnableActivityTracking.Title"),
            t("Menu.Integrations.EnableActivityTracking.Description"),
            Some(&format!("{WIKI}/features/activity-tracking/")),
            &mut settings.enable_activity_tracking,
        );
        // the others cannot do anything without it
        if changed && !settings.enable_activity_tracking {
            settings.show_server_details = false;
            settings.show_game_in_title = false;
            settings.use_disable_app_patch = false;
            settings.use_discord_rich_presence = false;
            settings.hide_rpc_buttons = true;
            settings.show_account_on_rich_presence = false;
        }
        ui.add_enabled_ui(settings.enable_activity_tracking, |ui| {
            toggle_card(
                ui,
                t("Menu.Integrations.QueryServerLocation.Title"),
                &tf("Menu.Integrations.QueryServerLocation.Description", &[&"https://ipinfo.io"]),
                Some(&format!("{WIKI}/features/server-location-hints/")),
                &mut settings.show_server_details,
            );
            toggle_card(
                ui,
                t("Ruststrap.GameTitle"),
                t("Ruststrap.GameTitle.Description"),
                None,
                &mut settings.show_game_in_title,
            );
            let page = format!("{WIKI}/features/dont-exit-to-desktop-app/");
            toggle_card(
                ui,
                t("Menu.Integrations.DesktopApp.Title"),
                &tf("Menu.Integrations.DesktopApp.Description", &[&page]),
                Some(&page),
                &mut settings.use_disable_app_patch,
            );
        });

        section(ui, t("Common.DiscordRichPresence"));
        let color = palette(ui).text_secondary;
        let page = format!("{WIKI}/features/discord-rich-presence/");
        markdown(ui, &tf("Menu.Integrations.RequiresActivityTracking", &[&page]), 14.0, color);
        ui.add_enabled_ui(settings.enable_activity_tracking, |ui| {
            let page = format!("{HELP_URL}discord-rich-presence-not-working/");
            let changed = toggle_card(
                ui,
                t("Menu.Integrations.ShowGameActivity.Title"),
                &tf("Menu.Integrations.ShowGameActivity.Description", &[&page]),
                None,
                &mut settings.use_discord_rich_presence,
            );
            if changed && !settings.use_discord_rich_presence {
                settings.hide_rpc_buttons = true;
                settings.show_account_on_rich_presence = false;
            }
        });
        ui.add_enabled_ui(settings.use_discord_rich_presence, |ui| {
            let mut allow_joining = !settings.hide_rpc_buttons;
            toggle_card(
                ui,
                t("Menu.Integrations.AllowActivityJoining.Title"),
                t("Menu.Integrations.AllowActivityJoining.Description"),
                None,
                &mut allow_joining,
            );
            settings.hide_rpc_buttons = !allow_joining;
            toggle_card(
                ui,
                t("Menu.Integrations.ShowAccountOnProfile.Title"),
                t("Menu.Integrations.ShowAccountOnProfile.Description"),
                None,
                &mut settings.show_account_on_rich_presence,
            );
        });

        section(ui, t("Menu.Integrations.Custom.Title"));
        secondary(ui, t("Menu.Integrations.Custom.Description"));
        self.custom_integrations(ui);
    }

    fn custom_integrations(&mut self, ui: &mut Ui) {
        let list = &mut self.settings.custom_integrations;
        let names: Vec<String> = list.iter().map(|i| i.name.clone()).collect();
        let action = list_with_details(ui, "integrations", &names, &mut self.selected_integration, |ui, index| {
            let integration = &mut list[index];
            let width = ui.available_width();
            secondary(ui, t("Common.Name"));
            text_input(ui, &mut integration.name, width, "");
            secondary(ui, t("Menu.Integrations.Custom.AppLocation"));
            ui.horizontal(|ui| {
                let browse = FluentButton::new(t("Common.Browse")).glyph(glyph::FOLDER);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(browse).clicked() {
                        if let Some(file) = rfd::FileDialog::new().pick_file() {
                            integration.name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                            integration.location = file.display().to_string();
                        }
                    }
                    let width = ui.available_width();
                    text_input(ui, &mut integration.location, width, r"C:\Windows\System32\cmd.exe");
                });
            });
            secondary(ui, t("Menu.Integrations.Custom.LaunchArgs"));
            let hint = format!("/k echo {}", t("Menu.Integrations.Custom.LaunchArgs.Placeholder"));
            let args = TextEdit::multiline(&mut integration.launch_args)
                .desired_rows(2)
                .desired_width(width)
                .hint_text(RichText::new(hint).color(palette(ui).text_tertiary))
                .margin(Margin::symmetric(10, 7));
            ui.add(args);
            ui.checkbox(&mut integration.auto_close, t("Menu.Integrations.Custom.AutoClose"));
        }, t("Menu.Integrations.Custom.NoneSelected"));
        match action {
            Some(ListAction::New) => {
                let name = t("Menu.Integrations.Custom.NewIntegration").to_string();
                list.push(CustomIntegration { name, ..Default::default() });
                self.selected_integration = Some(list.len() - 1);
            }
            Some(ListAction::Delete(index)) => {
                list.remove(index);
                self.selected_integration = list.len().checked_sub(1);
            }
            None => {}
        }
    }

    // ---- bootstrapper ----

    fn behaviour(&mut self, ui: &mut Ui) {
        secondary(ui, t("Menu.Behaviour.Description"));
        toggle_card(
            ui,
            t("Menu.Behaviour.ConfirmLaunches.Title"),
            t("Menu.Behaviour.ConfirmLaunches.Description"),
            None,
            &mut self.settings.confirm_launches,
        );
        toggle_card(
            ui,
            t("Menu.Behaviour.BackgroundUpdates.Title"),
            t("Menu.Behaviour.BackgroundUpdates.Description"),
            None,
            &mut self.settings.background_updates_enabled,
        );
        ui.add_enabled_ui(!self.is_roblox_missing, |ui| {
            let mut reinstall = self.state.force_reinstall || self.is_roblox_missing;
            let changed = toggle_card(
                ui,
                t("Menu.Behaviour.ForceRobloxReinstall.Title"),
                t("Menu.Behaviour.ForceRobloxReinstall.Description"),
                None,
                &mut reinstall,
            );
            if changed {
                self.state.force_reinstall = reinstall;
            }
        });
    }

    // ---- mods ----

    fn mods(&mut self, ui: &mut Ui) {
        secondary(ui, t("Menu.Mods.Description"));
        ui.columns(2, |columns| {
            let description = t("Menu.Mods.OpenModsFolder.Description");
            if action_card(&mut columns[0], glyph::FOLDER, t("Menu.Mods.OpenModsFolder.Title"), description).clicked() {
                let _ = fs::create_dir_all(paths::modifications());
                win::open(paths::modifications());
            }
            if action_card(&mut columns[1], glyph::HELP, t("Common.Help"), t("Menu.Mods.Help.Description")).clicked() {
                win::open(format!("{WIKI}/features/modding/"));
            }
        });
        let description = t("Menu.Mods.Misc.CompatibilitySettings.Description");
        if action_card(ui, glyph::WINDOW, t("Menu.Mods.Misc.CompatibilitySettings.Title"), description).clicked() {
            if PLAYER.is_installed() {
                win::show_compatibility_settings(&PLAYER.executable_path());
            } else {
                frontend::message_box(t("Common.RobloxNotInstalled"), Icon::Error, Buttons::Ok);
            }
        }

        section(ui, t("Common.Presets"));
        let options = &mut self.options;
        option_card(
            ui,
            t("Menu.Mods.Presets.MouseCursor.Title"),
            t("Menu.Mods.Presets.MouseCursor.Description"),
            None,
            |ui| combo(ui, "cursor", 200.0, &mut options.cursor, Cursor::ALL.map(|c| (c, c.name().into()))),
        );
        toggle_card(
            ui,
            t("Menu.Mods.Presets.OldAvatarEditor.Title"),
            t("Menu.Mods.Presets.OldAvatarEditor.Description"),
            None,
            &mut options.old_avatar_background,
        );
        toggle_card(
            ui,
            t("Menu.Mods.Presets.OldCharacterSounds.Title"),
            t("Menu.Mods.Presets.OldCharacterSounds.Description"),
            None,
            &mut options.old_sounds,
        );
        option_card(
            ui,
            t("Menu.Mods.Presets.EmojiType.Title"),
            t("Menu.Mods.Presets.EmojiType.Description"),
            None,
            |ui| combo(ui, "emoji", 200.0, &mut options.emoji, Emoji::ALL.map(|e| (e, e.name().into()))),
        );

        section(ui, t("Common.Miscellaneous"));
        option_card(ui, t("Menu.Mods.Misc.CustomFont.Title"), "", None, |ui| {
            if options.font.is_some() {
                let remove = FluentButton::new(t("Menu.Mods.Misc.CustomFont.Remove"))
                    .glyph(glyph::DELETE)
                    .kind(ButtonKind::Danger);
                if ui.add(remove).clicked() {
                    options.font = None;
                }
            } else if ui.add(FluentButton::new(t("Menu.Mods.Misc.CustomFont.Choose")).glyph(glyph::ADD)).clicked() {
                let picked = rfd::FileDialog::new().add_filter(t("Menu.FontFiles"), &["ttf", "otf", "ttc"]).pick_file();
                match picked {
                    Some(font) if mods::is_font(&font) => options.font = Some(font),
                    Some(_) => {
                        frontend::message_box(t("Menu.Mods.Misc.CustomFont.Invalid"), Icon::Error, Buttons::Ok);
                    }
                    None => {}
                }
            }
        });
    }

    // ---- fast flags ----

    fn fast_flags(&mut self, ui: &mut Ui) {
        secondary(ui, t("Menu.FastFlags.Description"));
        let page = format!("{WIKI}/features/engine-settings/");
        notice(ui, &tf("Menu.FastFlags.Notice", &[&page]));
        toggle_card(
            ui,
            t("Menu.FastFlags.ManagerEnabled.Title"),
            t("Menu.FastFlags.ManagerEnabled.Description"),
            None,
            &mut self.settings.use_fast_flag_manager,
        );

        // it is made of fast flags for the most part
        ui.add_enabled_ui(self.settings.use_fast_flag_manager, |ui| {
            let mode = &mut self.settings.performance_mode;
            option_card(ui, t("Ruststrap.Performance"), mode.description(), None, |ui| {
                combo(ui, "performance", 200.0, mode, PerformanceMode::ALL.iter().map(|m| (*m, m.name().into())));
            });
        });
        let is_controlled =
            self.settings.use_fast_flag_manager && self.settings.performance_mode != PerformanceMode::Off;
        let note = if is_controlled { t("Ruststrap.Performance.Controlled") } else { "" };

        section(ui, t("Common.Presets"));
        let color = palette(ui).text_secondary;
        let fullscreen = format!("{page}#exclusive-fullscreen");
        markdown(ui, &tf("Menu.FastFlags.Presets.D3DExclusiveFullscreenInfo", &[&fullscreen]), 14.0, color);

        let choose = |ui: &mut Ui, id: &str, flag: &str, options: &[(&'static str, Option<&'static str>)]| {
            let current = fast_flags::get(flag);
            let mut index = options.iter().position(|(_, value)| *value == current.as_deref()).unwrap_or(0);
            let names = options.iter().enumerate().map(|(i, (name, _))| (i, name.to_string()));
            combo(ui, id, 200.0, &mut index, names).then(|| options[index].1)
        };
        ui.add_enabled_ui(!is_controlled, |ui| {
            option_card(ui, t("Menu.FastFlags.Presets.MSAA.Title"), note, None, |ui| {
                if let Some(value) = choose(ui, "msaa", fast_flags::MSAA, &fast_flags::msaa_options()) {
                    fast_flags::set(fast_flags::MSAA, value);
                }
            });
            let mut fix_scaling = fast_flags::get(fast_flags::DISABLE_SCALING).as_deref() == Some("True");
            let changed = toggle_card(
                ui,
                t("Menu.FastFlags.Presets.FixDisplayScaling.Title"),
                note,
                Some(&format!("{page}#preserving-rendering-quality")),
                &mut fix_scaling,
            );
            if changed {
                fast_flags::set(fast_flags::DISABLE_SCALING, fix_scaling.then_some("True"));
            }
            option_card(ui, t("Menu.FastFlags.Presets.TextureQuality.Title"), note, None, |ui| {
                let options = fast_flags::texture_options();
                if let Some(level) = choose(ui, "textures", fast_flags::TEXTURE_LEVEL, &options) {
                    fast_flags::set_texture_quality(level);
                }
            });
        });

        ui.add_space(16.0);
        let mut reset = self.flags_before_reset.is_some();
        if toggle_card(ui, t("Menu.FastFlags.Reset.Title"), "", None, &mut reset) {
            FAST_FLAGS.update(|flags| match self.flags_before_reset.take() {
                Some(previous) => *flags = previous,
                None => self.flags_before_reset = Some(std::mem::take(flags)),
            });
        }
        // the player ignores most flags, so this is only of use with Studio
        if self.has_studio {
            let description = t("Menu.FastFlags.Editor.Description");
            if action_card(ui, glyph::EDIT, t("Menu.FastFlagEditor.Title"), description).clicked() {
                self.page = Page::FastFlagEditor;
            }
        }
    }

    fn flag_editor_page(&mut self, ui: &mut Ui) {
        let colors = palette(ui);
        let editor = &mut self.flag_editor;
        secondary(ui, t("Menu.FastFlagEditor.Description"));
        let thread = "https://devforum.roblox.com/t/allowlist-for-local-client-configuration-via-fast-flags/3966569";
        markdown(ui, &tf("Menu.FastFlagEditor.AllowlistInformation", &[&thread]), 14.0, colors.text_secondary);
        notice(ui, &format!("{} {}", t("Menu.FastFlagEditor.BannerTitle"), t("Menu.FastFlagEditor.BannerText")));

        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            back = ui.add(FluentButton::new(t("Menu.FastFlagEditor.Back")).glyph(glyph::BACK)).clicked();
            if ui.add(FluentButton::new(t("Menu.FastFlagEditor.AddNew")).glyph(glyph::ADD)).clicked() {
                editor.add = Some(AddFlagDialog {
                    importing: false,
                    name: String::new(),
                    value: String::new(),
                    json: String::new(),
                    error: String::new(),
                });
            }
            let delete = FluentButton::new(t("Menu.FastFlagEditor.DeleteSelected"))
                .glyph(glyph::DELETE)
                .kind(ButtonKind::Danger);
            if ui.add_enabled(!editor.selected.is_empty(), delete).clicked() {
                editor.selected.drain(..).for_each(|name| fast_flags::set(&name, None));
            }
            ui.toggle_value(&mut editor.show_presets, t("Menu.FastFlagEditor.ShowPresetFlags"));
            if ui.add(FluentButton::new(t("Menu.FastFlagEditor.ExportJson")).glyph(glyph::EXPORT)).clicked() {
                ui.ctx().copy_text(serde_json::to_string_pretty(&FAST_FLAGS.get()).unwrap_or_default());
                let message = t("Menu.FastFlagEditor.JsonCopiedToClipboard");
                frontend::message_box(message, Icon::Information, Buttons::Ok);
            }
        });
        text_input(ui, &mut editor.search, 320.0, t("Menu.FastFlagEditor.Search"));
        flag_table(ui, editor);
        if let Some(mut dialog) = editor.add.take() {
            if !dialog.show(ui.ctx()) {
                editor.add = Some(dialog);
            }
        }
        if back {
            self.page = Page::FastFlags;
        }
    }

    // ---- appearance ----

    fn appearance(&mut self, ui: &mut Ui) {
        if !self.all_fonts_loaded {
            // the language list has every script in it
            self.all_fonts_loaded = true;
            super::load_fonts(ui.ctx(), true);
        }
        secondary(ui, t("Menu.Appearance.Description"));
        option_card(ui, t("Menu.Appearance.Global.Theme.Title"), "", None, |ui| {
            let themes = Theme::ALL.iter().map(|theme| (*theme, theme.name().to_string()));
            if combo(ui, "theme", 200.0, &mut self.settings.theme, themes) {
                let dark = self.settings.theme.is_dark();
                apply_theme(ui.ctx(), dark);
                let system = if dark { egui::SystemTheme::Dark } else { egui::SystemTheme::Light };
                ui.ctx().send_viewport_cmd(ViewportCommand::SetTheme(system));
            }
        });
        option_card(
            ui,
            t("Menu.Appearance.Language.Title"),
            t("Menu.Appearance.Language.Description"),
            None,
            |ui| {
                let codes = locale::SUPPORTED.iter().map(|(code, _)| *code);
                let mut current = codes.clone().find(|code| *code == self.settings.locale).unwrap_or("nil");
                if combo(ui, "language", 200.0, &mut current, codes.map(|c| (c, locale::name_of(c).to_string()))) {
                    self.settings.locale = current.into();
                }
            },
        );

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                let preview = FluentButton::new(t("Menu.Appearance.Preview")).min_size(vec2(120.0, 32.0));
                if ui.add(preview).clicked() {
                    self.preview.open(ui.ctx(), Look::from_settings(&self.settings));
                }
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.label(title(t("Menu.Appearance.Bootstrapper.Title"), 20.0));
                    secondary(ui, t("Menu.Appearance.Bootstrapper.Description"));
                });
            });
        });
        option_card(
            ui,
            t("Menu.Appearance.Style.Title"),
            t("Menu.Appearance.Style.Description"),
            None,
            |ui| {
                let styles = BootstrapperStyle::SELECTIONS.map(|style| (style, style.name().to_string()));
                combo(ui, "style", 200.0, &mut self.settings.bootstrapper_style, styles);
            },
        );
        if self.settings.bootstrapper_style == BootstrapperStyle::CustomDialog {
            self.custom_themes(ui);
        }
        option_card(ui, t("Menu.Appearance.Icon.Title"), t("Menu.Appearance.Icon.Description"), None, |ui| {
            let selected = self.settings.bootstrapper_icon;
            let icons = &self.icons;
            egui::ComboBox::from_id_salt("icon").width(200.0).height(360.0).selected_text(selected.name()).show_ui(
                ui,
                |ui| {
                    for (icon, texture) in icons {
                        ui.horizontal(|ui| {
                            match texture {
                                Some(texture) if *icon != BootstrapperIcon::IconCustom => {
                                    ui.image((texture.id(), vec2(18.0, 18.0)));
                                }
                                _ => ui.add_space(26.0),
                            }
                            ui.selectable_value(&mut self.settings.bootstrapper_icon, *icon, icon.name());
                        });
                    }
                },
            );
        });

        card_frame(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let colors = palette(ui);
            ui.label(t("Menu.Appearance.Customisation.Title"));
            let small = |text: &str| RichText::new(text).size(12.0).color(colors.text_tertiary);
            ui.label(small(t("Menu.Appearance.Customisation.Description")));
            ui.separator();
            let settings = &mut self.settings;
            let width = ui.available_width();
            ui.label(t("Menu.Appearance.CustomisationTitle.Title"));
            text_input(ui, &mut settings.bootstrapper_title, width, "");
            ui.label(small(t("Menu.Appearance.CustomisationTitle.Description")));
            ui.add_space(4.0);
            ui.label(t("Menu.Appearance.CustomisationIcon.Title"));
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let location = &mut settings.bootstrapper_icon_custom_location;
                    let mut changed = false;
                    if ui.add(FluentButton::new(t("Common.Browse")).glyph(glyph::FOLDER)).clicked() {
                        let picked = rfd::FileDialog::new().add_filter(t("Menu.IconFiles"), &["ico"]).pick_file();
                        if let Some(file) = picked {
                            *location = file.display().to_string();
                            changed = true;
                        }
                    }
                    let width = ui.available_width();
                    changed |= text_input(ui, location, width, "").changed();
                    if changed && !location.is_empty() {
                        settings.bootstrapper_icon = BootstrapperIcon::IconCustom;
                    } else if changed && settings.bootstrapper_icon == BootstrapperIcon::IconCustom {
                        settings.bootstrapper_icon = BootstrapperIcon::Ruststrap;
                    }
                });
            });
            ui.add(Label::new(small(t("Menu.Appearance.CustomisationIcon.Description"))).wrap());
        });
    }

    fn select_theme(&mut self, name: Option<String>) {
        self.themes = theme_editor::list();
        self.theme_name = name.clone().unwrap_or_default();
        self.settings.selected_custom_theme = name;
    }

    fn edit_theme(&mut self, name: &str) {
        match Editor::open(name) {
            Ok(editor) => {
                self.theme_editor = Some(editor);
                self.page = Page::ThemeEditor;
            }
            Err(error) => {
                frontend::message_box(&format!("{error:#}"), Icon::Error, Buttons::Ok);
            }
        }
    }

    fn custom_themes(&mut self, ui: &mut Ui) {
        enum Action {
            Rename,
            Edit,
            Export,
        }
        let before = self.settings.selected_custom_theme.clone();
        let mut selected = before.as_ref().and_then(|name| self.themes.iter().position(|n| n == name));
        let mut action = None;
        let name = &mut self.theme_name;
        let list_action = list_with_details(ui, "themes", &self.themes, &mut selected, |ui, _| {
            let width = ui.available_width();
            secondary(ui, t("Common.Name"));
            text_input(ui, name, width, "");
            ui.horizontal_wrapped(|ui| {
                for (text, icon, result) in [
                    (t("Common.Rename"), glyph::RENAME, Action::Rename),
                    (t("Common.Edit"), glyph::EDIT, Action::Edit),
                    (t("Common.Export"), glyph::EXPORT, Action::Export),
                ] {
                    if ui.add(FluentButton::new(text).glyph(icon)).clicked() {
                        action = Some(result);
                    }
                }
            });
        }, t("Menu.Appearance.CustomThemes.NoneSelected"));

        let current = selected.and_then(|i| self.themes.get(i).cloned());
        if current != before {
            self.select_theme(current.clone());
        }
        let fail = |message: String| {
            frontend::message_box(&message, Icon::Error, Buttons::Ok);
        };
        match (list_action, &current) {
            (Some(ListAction::New), _) => self.add_theme = Some(AddDialog::new()),
            (Some(ListAction::Delete(_)), Some(name)) => match theme_editor::delete(name) {
                Ok(()) => {
                    let next = theme_editor::list().pop();
                    self.select_theme(next);
                }
                Err(error) => fail(tf("Menu.Appearance.CustomThemes.DeleteFailed", &[name, &format!("{error:#}")])),
            },
            _ => {}
        }
        if let (Some(action), Some(name)) = (action, current) {
            match action {
                Action::Rename if self.theme_name == name => {}
                Action::Rename => match theme_editor::rename(&name, &self.theme_name) {
                    Ok(()) => self.select_theme(Some(self.theme_name.clone())),
                    Err(error) => {
                        fail(tf("Menu.Appearance.CustomThemes.RenameFailed", &[&name, &format!("{error:#}")]))
                    }
                },
                Action::Edit => self.edit_theme(&name),
                Action::Export => {
                    if let Err(error) = theme_editor::export(&name) {
                        fail(format!("{error:#}"));
                    }
                }
            }
        }

        if let Some(dialog) = &mut self.add_theme {
            match dialog.show(ui.ctx()) {
                AddResult::Open => {}
                AddResult::Cancelled => self.add_theme = None,
                AddResult::Created { name, edit } => {
                    self.add_theme = None;
                    self.select_theme(Some(name.clone()));
                    if edit {
                        self.edit_theme(&name);
                    }
                }
            }
        }
    }

    fn theme_editor_page(&mut self, ui: &mut Ui) {
        let back = match &mut self.theme_editor {
            Some(editor) => editor.ui(ui, &mut self.preview) && editor.confirm_close(),
            None => true,
        };
        if back {
            self.theme_editor = None;
            self.page = Page::Appearance;
        }
    }

    // ---- shortcuts ----

    fn shortcuts(&mut self, ui: &mut Ui) {
        secondary(ui, t("Menu.Shortcuts.Description"));
        let page = format!("{WIKI}/info/using-roblox-icons-for-shortcuts/");
        toggle_card(
            ui,
            t("Menu.Shortcuts.ExtractIcons.Title"),
            &tf("Menu.Shortcuts.ExtractIcons.Description", &[&page]),
            None,
            &mut self.options.extract_icons,
        );
        let [desktop, start_menu, player, studio, settings] = &mut self.options.shortcuts;

        section(ui, t("Menu.Shortcuts.General.Title"));
        secondary(ui, t("Menu.Shortcuts.General.Description"));
        ui.columns(2, |columns| {
            toggle_card(&mut columns[0], t("Common.Shortcuts.Desktop"), "", None, desktop);
            toggle_card(&mut columns[1], t("Common.Shortcuts.StartMenu"), "", None, start_menu);
        });

        section(ui, t("Menu.Shortcuts.Function.Title"));
        secondary(ui, t("Menu.Shortcuts.Function.Description"));
        let mut cards = vec![(t("LaunchMenu.LaunchRoblox"), player)];
        if self.has_studio {
            cards.push((t("LaunchMenu.LaunchRobloxStudio"), studio));
        }
        cards.push((t("Menu.Title"), settings));
        ui.columns(cards.len(), |columns| {
            for (column, (name, on)) in columns.iter_mut().zip(cards) {
                toggle_card(column, name, "", None, on);
            }
        });
    }

    // ---- Ruststrap ----

    fn ruststrap(&mut self, ui: &mut Ui) {
        secondary(ui, t("Menu.Bloxstrap.Description"));
        // builds without a repository have nowhere to get updates from
        if crate::app::RELEASE_REPOSITORY.is_some() {
            toggle_card(
                ui,
                t("Menu.Behaviour.AutoUpdate.Title"),
                t("Menu.Behaviour.AutoUpdate.Description"),
                None,
                &mut self.settings.check_for_updates,
            );
        }
        toggle_card(ui, t("Ruststrap.Newsfeed"), "", None, &mut self.settings.show_newsfeed);

        card_frame(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let export = FluentButton::new(t("Common.Export")).glyph(glyph::EXPORT);
                    if ui.add_enabled(self.export_config || self.export_logs, export).clicked() {
                        if let Err(error) = export_data(self.export_config, self.export_logs) {
                            frontend::message_box(&format!("{error:#}"), Icon::Error, Buttons::Ok);
                        }
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(t("Menu.Bloxstrap.ExportData.Title"));
                        let text = RichText::new(t("Menu.Bloxstrap.ExportData.Description"));
                        let color = palette(ui).text_tertiary;
                        ui.add(Label::new(text.size(12.0).color(color)).wrap());
                    });
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.export_config, t("Menu.Bloxstrap.ExportData.ExportConfig"));
                ui.checkbox(&mut self.export_logs, t("Menu.Bloxstrap.ExportData.ExportLogs"));
            });
        });
    }
}

fn export_data(config: bool, logs: bool) -> Result<()> {
    let timestamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let picked = rfd::FileDialog::new()
        .set_file_name(format!("ruststrap-export-{timestamp}.zip"))
        .add_filter(t("FileTypes.ZipArchive"), &["zip"])
        .save_file();
    let Some(archive) = picked else { return Ok(()) };

    let mut files: Vec<(&str, PathBuf)> = Vec::new();
    if config {
        files.extend([SETTINGS.path(), STATE.path(), FAST_FLAGS.path()].map(|path| ("Config", path)));
    }
    if logs {
        files.extend(fs::read_dir(paths::logs())?.flatten().map(|entry| ("Logs", entry.path())));
    }
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive)?);
    for (folder, path) in files {
        let Ok(data) = fs::read(&path) else { continue };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        zip.start_file(format!("{folder}/{name}"), zip::write::SimpleFileOptions::default())?;
        zip.write_all(&data)?;
    }
    zip.finish()?;
    win::show_in_explorer(&archive);
    Ok(())
}

fn notice(ui: &mut Ui, text: &str) {
    let colors = palette(ui);
    card_frame(ui).fill(colors.caution).stroke(Stroke::NONE).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal(|ui| {
            ui.label(super::icon_text(glyph::WARNING, 18.0));
            ui.vertical(|ui| markdown(ui, text, 14.0, colors.text));
        });
    });
}

// ---- list with details ----

enum ListAction {
    New,
    Delete(usize),
}

/// A list on the left, with the details of the selected item on the right.
fn list_with_details(
    ui: &mut Ui,
    id: &str,
    names: &[String],
    selected: &mut Option<usize>,
    details: impl FnOnce(&mut Ui, usize),
    none_selected: &str,
) -> Option<ListAction> {
    let mut action = None;
    *selected = selected.filter(|index| *index < names.len());
    card_frame(ui).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(250.0, 260.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(250.0);
                let frame = Frame::new().fill(palette(ui).background).corner_radius(4).inner_margin(Margin::same(4));
                frame.show(ui, |ui| {
                    ScrollArea::vertical().id_salt(id).max_height(200.0).auto_shrink(false).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (index, name) in names.iter().enumerate() {
                            let item = egui::Button::selectable(*selected == Some(index), name)
                                .truncate()
                                .min_size(vec2(ui.available_width(), 28.0));
                            if ui.add(item).clicked() {
                                *selected = Some(index);
                            }
                        }
                    });
                });
                ui.horizontal(|ui| {
                    if ui.add(FluentButton::new(t("Common.New")).glyph(glyph::ADD)).clicked() {
                        action = Some(ListAction::New);
                    }
                    let delete = FluentButton::new(t("Common.Delete")).glyph(glyph::DELETE).kind(ButtonKind::Danger);
                    if ui.add_enabled(selected.is_some(), delete).clicked() {
                        action = selected.map(ListAction::Delete);
                    }
                });
            });
            ui.add_space(8.0);
            ui.vertical(|ui| match *selected {
                Some(index) => details(ui, index),
                None => drop(secondary(ui, none_selected)),
            });
        });
    });
    action
}

// ---- fast flag editor ----

fn flag_table(ui: &mut Ui, editor: &mut FlagEditor) {
    let colors = palette(ui);
    let search = editor.search.to_lowercase();
    let rows: Vec<(String, String)> = FAST_FLAGS
        .get()
        .0
        .into_iter()
        .filter(|(name, _)| editor.show_presets || !fast_flags::PRESETS.contains(&name.as_str()))
        .filter(|(name, _)| name.to_lowercase().contains(&search))
        .collect();
    let name_width = (ui.available_width() * 0.6).max(200.0);

    ui.horizontal(|ui| {
        ui.allocate_ui(vec2(name_width, 24.0), |ui| {
            ui.set_width(name_width);
            ui.label(title(t("Common.Name"), 14.0));
        });
        ui.label(title(t("Common.Value"), 14.0));
    });
    ui.separator();

    ScrollArea::vertical().id_salt("flags").auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (name, value) in &rows {
            let is_selected = editor.selected.contains(name);
            let width = ui.available_width() - 14.0;
            let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
            if is_selected || response.hovered() {
                let fill = if is_selected { colors.accent.gamma_multiply(0.5) } else { colors.card };
                ui.painter().rect_filled(rect, 4.0, fill);
            }
            let (left, right) = rect.split_left_right_at_x(rect.left() + name_width);
            for (is_name, cell, text) in [(true, left, name), (false, right, value)] {
                let is_editing = editor.editing.as_ref().is_some_and(|(flag, n, _)| flag == name && *n == is_name);
                if is_editing {
                    edit_flag(ui, editor, cell, name, value);
                } else {
                    let painter = ui.painter().with_clip_rect(cell.shrink2(vec2(4.0, 0.0)));
                    let at = pos2(cell.left() + 8.0, cell.center().y);
                    painter.text(at, Align2::LEFT_CENTER, text, egui::FontId::proportional(14.0), colors.text);
                }
            }
            if response.double_clicked() {
                let is_name = response.interact_pointer_pos().is_some_and(|at| left.contains(at));
                editor.editing = Some((name.clone(), is_name, if is_name { name.clone() } else { value.clone() }));
            } else if response.clicked() {
                let keep = ui.input(|i| i.modifiers.command || i.modifiers.shift);
                if !keep {
                    editor.selected.clear();
                }
                if is_selected && keep {
                    editor.selected.retain(|n| n != name);
                } else {
                    editor.selected.push(name.clone());
                }
            }
        }
    });
}

fn edit_flag(ui: &mut Ui, editor: &mut FlagEditor, cell: egui::Rect, name: &str, value: &str) {
    let Some((_, is_name, text)) = &mut editor.editing else { return };
    let response = ui.put(cell.shrink(2.0), TextEdit::singleline(text).margin(Margin::symmetric(6, 4)));
    if !response.lost_focus() {
        response.request_focus();
        return;
    }
    let (is_name, text) = (*is_name, text.trim().to_string());
    editor.editing = None;
    let unchanged = text == if is_name { name } else { value };
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) || unchanged {
        return;
    }
    let (new_name, new_value) = if is_name { (text.as_str(), value) } else { (name, text.as_str()) };
    if is_name && fast_flags::get(new_name).is_some() {
        frontend::message_box(t("Menu.FastFlagEditor.AlreadyExists"), Icon::Information, Buttons::Ok);
    } else if let Err(error) = fast_flags::validate(new_name, new_value) {
        frontend::message_box(&error, Icon::Error, Buttons::Ok);
    } else {
        if is_name {
            fast_flags::set(name, None);
        }
        fast_flags::set(new_name, Some(new_value));
    }
}

impl AddFlagDialog {
    /// Returns whether the dialog is done.
    fn show(&mut self, context: &egui::Context) -> bool {
        let mut done = false;
        let modal = egui::Modal::new(Id::unique("add-flag")).show(context, |ui| {
            ui.set_width(480.0);
            ui.label(title(t("Dialog.AddFastFlag.Title"), 20.0));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.importing, false, t("Common.AddSingle"));
                ui.selectable_value(&mut self.importing, true, t("Common.ImportJson"));
            });
            ui.separator();
            if self.importing {
                if ui.add(FluentButton::new(t("Common.ImportFromFile")).glyph(glyph::FOLDER)).clicked() {
                    let picked = rfd::FileDialog::new().add_filter(t("FileTypes.JSONFiles"), &["json"]).pick_file();
                    if let Some(text) = picked.and_then(|file| fs::read_to_string(file).ok()) {
                        self.json = text;
                    }
                }
                ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    let hint = "{\n    \"FFlagExample\": \"True\"\n}";
                    let hint = RichText::new(hint).color(palette(ui).text_tertiary);
                    let input = TextEdit::multiline(&mut self.json).code_editor().desired_rows(10).hint_text(hint);
                    ui.add(input.desired_width(f32::INFINITY));
                });
            } else {
                ui.label(t("Common.Name"));
                text_input(ui, &mut self.name, 480.0, "FFlagExample");
                ui.label(t("Common.Value"));
                text_input(ui, &mut self.value, 480.0, "True");
            }
            if !self.error.is_empty() {
                let color = palette(ui).danger_hover;
                ui.add(Label::new(RichText::new(&self.error).color(color)).wrap());
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = FluentButton::new(t("Common.OK")).kind(ButtonKind::Accent).min_size(vec2(90.0, 32.0));
                if ui.add(ok).clicked() {
                    let result = if self.importing { import_flags(&self.json) } else { self.add_single() };
                    match result {
                        Ok(()) => done = true,
                        Err(error) => self.error = error,
                    }
                }
                done |= button(ui, t("Common.Cancel")).clicked();
            });
        });
        done || modal.should_close()
    }

    fn add_single(&self) -> Result<(), String> {
        let name = self.name.trim();
        if fast_flags::get(name).is_some() {
            return Err(t("Menu.FastFlagEditor.AlreadyExists").into());
        }
        fast_flags::validate(name, &self.value)?;
        fast_flags::set(name, Some(&self.value));
        Ok(())
    }
}

fn import_flags(json: &str) -> Result<(), String> {
    let flags = fast_flags::parse_import(json).map_err(|error| tf("Menu.FastFlagEditor.InvalidJSON", &[&error]))?;
    if flags.len() > 16 && !frontend::confirm(t("Menu.FastFlagEditor.LargeConfig"), Icon::Warning) {
        return Ok(());
    }
    let existing = FAST_FLAGS.get().0;
    let conflicts: Vec<&str> =
        flags.iter().filter(|(name, _)| existing.contains_key(name)).map(|(name, _)| name.as_str()).collect();
    let mut overwrite = false;
    if !conflicts.is_empty() {
        let mut names = conflicts.iter().take(25).copied().collect::<Vec<_>>().join(", ");
        if conflicts.len() > 25 {
            names += "...";
        }
        let message = tf("Menu.FastFlagEditor.ConflictingImport", &[&conflicts.len(), &names]);
        overwrite = frontend::confirm(&message, Icon::Question);
    }
    // one message for all that are wrong, instead of one each
    let mut errors = Vec::new();
    for (name, value) in &flags {
        if existing.contains_key(name) && !overwrite {
            continue;
        }
        match fast_flags::validate(name, value) {
            Ok(()) => fast_flags::set(name, Some(value)),
            Err(error) => errors.push(error),
        }
    }
    if !errors.is_empty() {
        errors.truncate(10);
        frontend::message_box(&errors.join("\n"), Icon::Error, Buttons::Ok);
    }
    Ok(())
}
