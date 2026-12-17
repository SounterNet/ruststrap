//! The installation wizard.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
};

use eframe::egui::{
    vec2, Align, CentralPanel, Frame, Layout, Margin, Panel, RichText, ScrollArea, Ui, ViewportCommand,
};

use crate::{
    frontend::{self, Icon},
    installer::{default_location, Installer},
    launch_handler::NextAction,
    locale::t,
};

use super::{
    action_card, glyph, markdown, navigation_item, palette, text_input, title, toggle_card, ButtonKind,
    FluentButton, Window,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Welcome,
    Install,
    Completion,
}

#[derive(Default)]
struct Outcome {
    action: Cell<NextAction>,
    finished: Cell<bool>,
}

struct InstallerWindow {
    page: Page,
    installer: Installer,
    error: String,
    outcome: Rc<Outcome>,
    /// Filled in from another thread, as the file dialog has a loop of its own.
    picked_folder: Arc<Mutex<Option<String>>>,
}

/// Returns what to do next, and whether the installation was completed.
pub fn show() -> (NextAction, bool) {
    let outcome = Rc::new(Outcome::default());
    let result = outcome.clone();
    let builder = super::window_builder(t("Installer.Title"), vec2(840.0, 540.0)).with_min_inner_size(vec2(760.0, 460.0));
    super::run_required(builder, |_| InstallerWindow {
        page: Page::Welcome,
        installer: Installer::default(),
        error: String::new(),
        outcome,
        picked_folder: Arc::default(),
    });
    (result.action.get(), result.finished.get())
}

impl Window for InstallerWindow {
    fn ui(&mut self, ui: &mut Ui) {
        if ui.input(|i| i.viewport().close_requested())
            && self.page == Page::Install
            && !frontend::confirm(t("Installer.ShouldCancel"), Icon::Warning)
        {
            ui.ctx().send_viewport_cmd(ViewportCommand::CancelClose);
        }
        if let Some(folder) = self.picked_folder.lock().unwrap().take() {
            self.installer.location = folder;
            self.error.clear();
        }

        let colors = palette(ui);
        let background = Frame::new().fill(colors.background);
        Panel::bottom("buttons").frame(background.inner_margin(Margin::symmetric(16, 12))).show(ui, |ui| self.buttons(ui));
        Panel::left("pages")
            .exact_size(200.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(background.inner_margin(Margin::same(12)))
            .show(ui, |ui| {
                ui.disable();
                ui.spacing_mut().item_spacing.y = 4.0;
                for (page, name) in [
                    (Page::Welcome, t("Installer.Welcome.Title")),
                    (Page::Install, t("Installer.Install.Title")),
                    (Page::Completion, t("Installer.Completion.Title")),
                ] {
                    navigation_item(ui, glyph::FORWARD, name, self.page == page);
                }
            });
        CentralPanel::default().frame(background.inner_margin(Margin::same(16))).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match self.page {
                Page::Welcome => {
                    ui.label(title(t("Installer.Welcome.Title"), 28.0));
                    markdown(ui, t("Ruststrap.Welcome"), 14.0, colors.text);
                    ui.add_space(16.0);
                    ui.label(t("Installer.Welcome.NextToContinue"));
                }
                Page::Install => self.install_page(ui),
                Page::Completion => self.completion_page(ui),
            });
        });
    }
}

impl InstallerWindow {
    fn buttons(&mut self, ui: &mut Ui) {
        let size = vec2(104.0, 32.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(FluentButton::new(t("Common.Close")).min_size(size)).clicked() {
                super::close_window(ui);
            }
            ui.add_space(4.0);
            let next = match self.page {
                Page::Install => t("Common.Navigation.Install"),
                _ => t("Common.Navigation.Next"),
            };
            let next = FluentButton::new(next).kind(ButtonKind::Accent).min_size(size);
            if ui.add_enabled(self.page != Page::Completion, next).clicked() {
                match self.page {
                    Page::Welcome => self.page = Page::Install,
                    Page::Install => self.install(),
                    Page::Completion => {}
                }
            }
            let back = FluentButton::new(t("Common.Navigation.Back")).min_size(size);
            if ui.add_enabled(self.page == Page::Install, back).clicked() {
                self.page = Page::Welcome;
            }
        });
    }

    fn install(&mut self) {
        match self.installer.check_location() {
            Ok(()) => {
                self.installer.install();
                self.outcome.finished.set(true);
                self.page = Page::Completion;
            }
            Err(error) => self.error = error,
        }
    }

    fn install_page(&mut self, ui: &mut Ui) {
        let colors = palette(ui);
        ui.label(title(t("Installer.Install.Location.Title"), 20.0));
        ui.label(t("Installer.Install.Location.Text"));
        super::card_frame(ui).show(ui, |ui| {
            super::row_from_right(ui, |ui| {
                if ui.add(FluentButton::new(t("Common.Reset")).glyph(glyph::RESET)).clicked() {
                    self.installer.location = default_location();
                    self.error.clear();
                }
                if ui.add(FluentButton::new(t("Common.Browse")).glyph(glyph::FOLDER)).clicked() {
                    let (target, context) = (self.picked_folder.clone(), ui.ctx().clone());
                    thread::spawn(move || {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            *target.lock().unwrap() = Some(folder.display().to_string());
                            context.request_repaint();
                        }
                    });
                }
                let width = ui.available_width();
                if text_input(ui, &mut self.installer.location, width, "").changed() {
                    self.error.clear();
                }
            });
        });
        if self.installer.existing_data_present() {
            ui.label(t("Installer.Install.Location.DataFound"));
        }
        if !self.error.is_empty() {
            ui.label(RichText::new(&self.error).color(colors.danger_hover));
        }

        ui.add_space(12.0);
        ui.label(title(t("Common.Shortcuts"), 20.0));
        ui.label(t("Installer.Install.Shortcuts.Description"));
        ui.columns(2, |columns| {
            toggle_card(&mut columns[0], t("Common.Shortcuts.Desktop"), "", None, &mut self.installer.desktop_shortcut);
            toggle_card(
                &mut columns[1],
                t("Common.Shortcuts.StartMenu"),
                "",
                None,
                &mut self.installer.start_menu_shortcut,
            );
        });
    }

    fn completion_page(&mut self, ui: &mut Ui) {
        ui.label(t("Installer.Completion.Text"));
        ui.add_space(8.0);
        for (icon, name, action) in [
            (glyph::SETTINGS, "Settings", NextAction::LaunchSettings),
            (glyph::PLAY, "Launch", NextAction::LaunchRoblox),
        ] {
            let header = t(&format!("Installer.Completion.{name}.Title"));
            let description = t(&format!("Installer.Completion.{name}.Description"));
            if action_card(ui, icon, header, description).clicked() {
                self.outcome.action.set(action);
                super::close_window(ui);
            }
        }
    }
}
