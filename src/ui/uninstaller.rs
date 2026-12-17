//! Confirms uninstalling.

use std::{cell::Cell, rc::Rc};

use eframe::egui::{vec2, Align, CentralPanel, Frame, Layout, Margin, RichText, Ui};

use crate::{
    app::PROJECT_NAME,
    locale::{t, tf},
    paths,
};

use super::{button, markdown, palette, title, ButtonKind, FluentButton, Window};

struct UninstallerWindow {
    keep_data: bool,
    confirmed: Rc<Cell<Option<bool>>>,
}

/// Returns whether to keep the user's data, or `None` if they changed their mind.
pub fn show() -> Option<bool> {
    let confirmed = Rc::new(Cell::new(None));
    let result = confirmed.clone();
    let builder = super::fixed_window(PROJECT_NAME, vec2(500.0, 400.0));
    super::run_required(builder, |_| UninstallerWindow { keep_data: true, confirmed });
    result.get()
}

impl Window for UninstallerWindow {
    fn ui(&mut self, ui: &mut Ui) {
        let colors = palette(ui);
        let frame = Frame::new().fill(colors.background).inner_margin(Margin::same(16));
        CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.label(title(t("Uninstaller.Title"), 20.0));
            markdown(ui, &tf("Uninstaller.Text", &[&"", &paths::base().display()]), 14.0, colors.text);
            ui.add_space(8.0);
            ui.checkbox(&mut self.keep_data, t("Uninstaller.KeepData.Label"));
            if self.keep_data {
                ui.label(RichText::new(t("Uninstaller.KeepData.Description")).color(colors.text_secondary));
            }
            ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                    if button(ui, t("Common.Cancel")).clicked() {
                        super::close_window(ui);
                    }
                    if ui.add(FluentButton::new(t("Uninstaller.Uninstall")).kind(ButtonKind::Danger)).clicked() {
                        self.confirmed.set(Some(self.keep_data));
                        super::close_window(ui);
                    }
                });
            });
        });
    }
}
