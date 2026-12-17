//! Credits and licenses.

use std::sync::LazyLock;

use eframe::egui::{self, vec2, CentralPanel, Frame, Margin, RichText, ScrollArea, Ui};
use serde::Deserialize;

use crate::{
    app::{PROJECT_NAME, VERSION},
    locale::{t, tf},
    win,
};

use super::{action_card, glyph, markdown, palette, section, title};

const CORESTRAP: &str = "https://github.com/selvoxel/corestrap";

#[derive(Deserialize)]
struct Credits {
    code: Vec<(String, String)>,
    ideas: Vec<(String, String)>,
    thanks: Vec<(String, String)>,
    /// By language.
    translators: Vec<(String, Vec<String>)>,
}

static CREDITS: LazyLock<Credits> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../assets/credits.json")).expect("credits.json is valid"));

/// Name, translation key of the license, and where to read it.
const LICENSES: [(&str, &str, &str); 8] = [
    ("Corestrap", "Menu.About.Licenses.MIT", "https://github.com/selvoxel/corestrap/blob/main/LICENSE"),
    (
        "Roblox Studio Mod Manager",
        "Menu.About.Licenses.MIT",
        "https://github.com/MaximumADHD/Roblox-Studio-Mod-Manager/blob/main/LICENSE",
    ),
    ("egui", "Menu.About.Licenses.MIT", "https://github.com/emilk/egui/blob/main/LICENSE-MIT"),
    ("windows-rs", "Menu.About.Licenses.MIT", "https://github.com/microsoft/windows-rs/blob/master/license-mit"),
    ("ureq", "Menu.About.Licenses.MIT", "https://github.com/algesten/ureq/blob/main/LICENSE-MIT"),
    ("zip2", "Menu.About.Licenses.MIT", "https://github.com/zip-rs/zip2/blob/master/LICENSE"),
    ("image", "Menu.About.Licenses.MIT", "https://github.com/image-rs/image/blob/main/LICENSE-MIT"),
    ("serde", "Menu.About.Licenses.MIT", "https://github.com/serde-rs/serde/blob/master/LICENSE-MIT"),
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    About,
    Translators,
    Licenses,
}

/// A separate window, which can be opened from several others.
#[derive(Default)]
pub struct About {
    open: bool,
    tab: Tab,
}

impl About {
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn show(&mut self, context: &egui::Context) {
        if !self.open {
            return;
        }
        let builder = super::window_builder(t("About.Title"), vec2(760.0, 560.0)).with_min_inner_size(vec2(560.0, 360.0));
        let id = egui::ViewportId::from_hash_of("about");
        let closed = context.show_viewport_immediate(id, builder, |ui, _| {
            self.ui(ui);
            ui.input(|i| i.viewport().close_requested())
        });
        if closed {
            self.open = false;
        }
    }

    fn ui(&mut self, ui: &mut Ui) {
        let frame = Frame::new().fill(palette(ui).background).inner_margin(Margin::same(16));
        CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (tab, name) in [
                    (Tab::About, t("Menu.About.Title")),
                    (Tab::Translators, t("About.Translators.Title")),
                    (Tab::Licenses, t("About.Licenses.Title")),
                ] {
                    ui.selectable_value(&mut self.tab, tab, name);
                }
            });
            ui.separator();
            ScrollArea::vertical().id_salt(self.tab as usize).auto_shrink(false).show(ui, |ui| match self.tab {
                Tab::About => about_tab(ui),
                Tab::Translators => translators_tab(ui),
                Tab::Licenses => licenses_tab(ui),
            });
        });
    }
}

fn about_tab(ui: &mut Ui) {
    let colors = palette(ui);
    ui.horizontal(|ui| {
        ui.label(title(PROJECT_NAME, 26.0));
        ui.label(RichText::new(tf("Menu.About.Version", &[&VERSION])).size(16.0).color(colors.text_tertiary));
    });
    markdown(ui, &tf("Ruststrap.About", &[&CORESTRAP]), 14.0, colors.text_secondary);

    section(ui, t("Menu.About.Contributors"));
    markdown(ui, t("Menu.About.Contributors.Description"), 14.0, colors.text_secondary);
    ui.columns(3, |columns| {
        for (column, (name, people)) in columns.iter_mut().zip([
            (t("Menu.About.Contributors.Code"), &CREDITS.code),
            (t("Menu.About.Contributors.FeatureIdeas"), &CREDITS.ideas),
            (t("Menu.About.Contributors.SpecialThanks"), &CREDITS.thanks),
        ]) {
            column.spacing_mut().item_spacing.y = 4.0;
            column.label(title(name, 15.0));
            for (person, url) in people {
                if column.link(person).clicked() {
                    win::open(url);
                }
            }
        }
    });
}

fn translators_tab(ui: &mut Ui) {
    let colors = palette(ui);
    let text = tf("About.Translators.Description", &[&"https://crowdin.com/project/bloxstrap"]);
    markdown(ui, &text, 14.0, colors.text_secondary);
    ui.columns(4, |columns| {
        // each language goes to the column that is the shortest so far
        let mut heights = [0usize; 4];
        for (language, people) in &CREDITS.translators {
            let shortest = (0..4).min_by_key(|i| heights[*i]).unwrap_or(0);
            heights[shortest] += people.len() + 3;
            let column = &mut columns[shortest];
            column.spacing_mut().item_spacing.y = 3.0;
            column.add_space(8.0);
            column.label(title(language, 15.0).color(colors.accent_hover));
            for person in people {
                column.add(egui::Label::new(person).truncate());
            }
        }
    });
}

fn licenses_tab(ui: &mut Ui) {
    ui.columns(2, |columns| {
        for (i, (name, license, url)) in LICENSES.iter().enumerate() {
            if action_card(&mut columns[i % 2], glyph::INFO, name, t(license)).clicked() {
                win::open(url);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_are_complete() {
        assert!(CREDITS.code.len() >= 13);
        assert!(CREDITS.translators.len() > 20);
        assert!(CREDITS.translators.iter().all(|(_, people)| !people.is_empty()));
    }
}
