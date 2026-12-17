//! Asks for a language before installing.

use eframe::egui::{self, vec2, CentralPanel, Frame, Margin, Panel, ScrollArea, Ui};

use crate::{
    locale::{self, t},
    settings::SETTINGS,
};

use super::{palette, secondary, title, ButtonKind, FluentButton, Window};

struct LanguageWindow {
    selected: &'static str,
}

pub fn show() {
    let builder = super::fixed_window(t("Dialog.LanguageSelector.Header"), vec2(420.0, 480.0));
    super::run_required(builder, |context| {
        super::load_fonts(&context.egui_ctx, true);
        LanguageWindow { selected: "nil" }
    });
}

impl Window for LanguageWindow {
    fn ui(&mut self, ui: &mut Ui) {
        let frame = Frame::new().fill(palette(ui).background).inner_margin(Margin::same(16));
        Panel::bottom("buttons").frame(frame).show_separator_line(false).show(ui, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let button = FluentButton::new(t("Common.OK")).kind(ButtonKind::Accent).min_size(vec2(96.0, 32.0));
                if ui.add(button).clicked() {
                    super::close_window(ui);
                }
            });
        });
        CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.label(title(t("Dialog.LanguageSelector.Header"), 20.0));
            secondary(ui, t("Dialog.LanguageSelector.Subtext"));
            ui.add_space(4.0);
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (code, _) in locale::SUPPORTED {
                    let name = locale::name_of(code);
                    let button = egui::Button::selectable(self.selected == *code, name)
                        .min_size(vec2(ui.available_width(), 32.0));
                    if ui.add(button).clicked() {
                        self.selected = code;
                        locale::set(code);
                        SETTINGS.update(|s| s.locale = code.to_string());
                    }
                }
            });
        });
    }
}
