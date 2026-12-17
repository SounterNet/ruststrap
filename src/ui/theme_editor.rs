//! Making, importing, exporting and editing custom bootstrapper themes.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{bail, Context, Result};
use eframe::egui::{
    self, text::LayoutJob, vec2, Color32, FontId, RichText, ScrollArea, TextBuffer, TextEdit, TextFormat, Ui,
};
use regex::Regex;

use crate::{
    bootstrapper::extract_zip,
    frontend::{self, Icon},
    locale::{t, tf},
    log, paths,
    settings::settings,
    theme_xml::{self, Template},
    win,
};

use super::{
    bootstrapper::{Look, Preview},
    button, combo, glyph, palette, text_input, title, ButtonKind, FluentButton,
};

// ---- files ----

fn theme_file(name: &str) -> PathBuf {
    paths::custom_themes().join(name).join("Theme.xml")
}

/// Names of all themes, in alphabetical order.
pub fn list() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(paths::custom_themes())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().join("Theme.xml").exists())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// Checks whether a name can be used for a folder that does not exist yet.
fn check_name(name: &str) -> Result<(), &'static str> {
    const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    let stem = name.split('.').next().unwrap_or("").trim().to_uppercase();
    let numbered = |prefix: &str| stem.strip_prefix(prefix).is_some_and(|n| n.len() == 1 && n != "0" && n.parse::<u8>().is_ok());

    if name.trim().is_empty() {
        Err("CustomTheme.Add.Errors.NameEmpty")
    } else if name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name.contains(char::is_control) {
        Err("CustomTheme.Add.Errors.NameIllegalCharacters")
    } else if RESERVED.contains(&stem.as_str()) || numbered("COM") || numbered("LPT") || name.ends_with(['.', ' ']) {
        Err("CustomTheme.Add.Errors.NameReserved")
    } else if theme_file(name).exists() {
        Err("CustomTheme.Add.Errors.NameTaken")
    } else {
        Ok(())
    }
}

fn unique_name(base: &str) -> String {
    if check_name(base).is_ok() {
        return base.into();
    }
    (1..).map(|i| format!("{base}_{i}")).find(|name| check_name(name).is_ok()).unwrap_or_else(|| base.into())
}

pub fn rename(old: &str, new: &str) -> Result<()> {
    if let Err(key) = check_name(new) {
        bail!("{}", t(key));
    }
    fs::rename(paths::custom_themes().join(old), paths::custom_themes().join(new))?;
    Ok(())
}

pub fn delete(name: &str) -> Result<()> {
    Ok(fs::remove_dir_all(paths::custom_themes().join(name))?)
}

/// Adds every file below `folder` to a zip archive.
pub fn zip_folder(folder: &Path, archive: &Path) -> Result<()> {
    let mut zip = zip::ZipWriter::new(fs::File::create(archive)?);
    let mut pending = vec![folder.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let name = path.strip_prefix(folder)?.to_string_lossy().replace('\\', "/");
            zip.start_file(name, zip::write::SimpleFileOptions::default())?;
            zip.write_all(&fs::read(&path)?)?;
        }
    }
    zip.finish()?;
    Ok(())
}

pub fn export(name: &str) -> Result<()> {
    let picked = rfd::FileDialog::new()
        .set_file_name(format!("{name}.zip"))
        .add_filter(t("FileTypes.ZipArchive"), &["zip"])
        .save_file();
    if let Some(archive) = picked {
        zip_folder(&paths::custom_themes().join(name), &archive)?;
        win::show_in_explorer(&archive);
    }
    Ok(())
}

/// Returns the name that the theme was given.
fn import(archive: &Path) -> Result<String> {
    let is_zip = archive.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if !is_zip {
        bail!("{}", t("CustomTheme.Add.Errors.FileNotZip"));
    }
    let stem = archive.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let zip = fs::File::open(archive).map_err(anyhow::Error::from).and_then(|f| Ok(zip::ZipArchive::new(f)?));
    let Ok(zip) = zip else { bail!("{}", t("CustomTheme.Add.Errors.ZipInvalidData")) };
    if !zip.file_names().any(|name| name == "Theme.xml") {
        bail!("{}", t("CustomTheme.Add.Errors.ZipMissingThemeFile"));
    }
    let name = unique_name(&stem);
    let folder = paths::custom_themes().join(&name);
    if let Err(error) = extract_zip(archive, &folder, |_, error| Err(error), |_| true) {
        let _ = fs::remove_dir_all(&folder);
        return Err(error);
    }
    Ok(name)
}

fn create(name: &str, template: Template) -> Result<()> {
    if let Err(key) = check_name(name) {
        bail!("{}", t(key));
    }
    let file = theme_file(name);
    fs::create_dir_all(file.parent().context("The theme has no folder")?)?;
    fs::write(file, template.contents())?;
    Ok(())
}

// ---- adding ----

/// The dialog for adding a theme.
pub struct AddDialog {
    importing: bool,
    name: String,
    template: Template,
    file: Option<PathBuf>,
    error: String,
}

pub enum AddResult {
    Open,
    Cancelled,
    Created { name: String, edit: bool },
}

impl AddDialog {
    pub fn new() -> Self {
        let name = unique_name(&tf("CustomTheme.DefaultName", &[&(list().len() + 1)]));
        Self { importing: false, name, template: Template::Simple, file: None, error: String::new() }
    }

    pub fn show(&mut self, context: &egui::Context) -> AddResult {
        let mut result = AddResult::Open;
        let modal = egui::Modal::new(egui::Id::unique("add-theme")).show(context, |ui| {
            ui.set_width(420.0);
            ui.label(title(t("CustomTheme.Add.Title"), 20.0));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.importing, false, t("Common.CreateNew"));
                ui.selectable_value(&mut self.importing, true, t("Common.Import"));
            });
            ui.separator();
            if self.importing {
                if ui.add(FluentButton::new(t("Common.ImportFromFile")).glyph(glyph::FOLDER)).clicked() {
                    self.error.clear();
                    let filter = t("FileTypes.ZipArchive");
                    self.file = rfd::FileDialog::new().add_filter(filter, &["zip"]).pick_file().or(self.file.take());
                }
                if let Some(file) = &self.file {
                    ui.add(egui::Label::new(file.display().to_string()).truncate());
                }
            } else {
                ui.label(t("Common.Name"));
                if text_input(ui, &mut self.name, 420.0, "").changed() {
                    self.error.clear();
                }
                ui.label(t("Common.Template"));
                combo(ui, "template", 200.0, &mut self.template, Template::ALL.map(|t| (t, t.name().to_string())));
            }
            if !self.error.is_empty() {
                let color = palette(ui).danger_hover;
                ui.label(RichText::new(&self.error).color(color));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ready = !self.importing || self.file.is_some();
                let ok = FluentButton::new(t("Common.OK")).kind(ButtonKind::Accent).min_size(vec2(90.0, 32.0));
                if ui.add_enabled(ready, ok).clicked() {
                    match self.finish() {
                        Ok(name) => result = AddResult::Created { name, edit: !self.importing },
                        Err(error) => self.error = format!("{error:#}"),
                    }
                }
                if button(ui, t("Common.Cancel")).clicked() {
                    result = AddResult::Cancelled;
                }
            });
        });
        if modal.should_close() && matches!(result, AddResult::Open) {
            result = AddResult::Cancelled;
        }
        result
    }

    fn finish(&self) -> Result<String> {
        match (&self.file, self.importing) {
            (Some(file), true) => import(file),
            _ => create(&self.name, self.template).map(|_| self.name.clone()),
        }
    }
}

// ---- editing ----

pub struct Editor {
    name: String,
    text: String,
    saved: String,
    notice: Option<(String, Instant)>,
}

impl Editor {
    pub fn open(name: &str) -> Result<Self> {
        let text = fs::read_to_string(theme_file(name))?.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        Ok(Self { name: name.into(), saved: text.clone(), text, notice: None })
    }

    /// Asks about unsaved changes. Returns whether the editor may be closed.
    pub fn confirm_close(&mut self) -> bool {
        use frontend::{Answer, Buttons};
        if self.text == self.saved {
            return true;
        }
        let message = tf("CustomTheme.Editor.ConfirmSave", &[&self.name]);
        match frontend::message_box(&message, Icon::Information, Buttons::YesNoCancel) {
            Answer::Yes => self.save(),
            Answer::No => true,
            _ => false,
        }
    }

    fn save(&mut self) -> bool {
        match fs::write(theme_file(&self.name), &self.text) {
            Ok(()) => {
                self.saved = self.text.clone();
                self.notice = Some((t("CustomTheme.Editor.Save.Success").into(), Instant::now()));
                true
            }
            Err(error) => {
                log!("Ui::ThemeEditor", "Could not save the theme: {error}");
                let message = format!("{}\n\n{error}", t("CustomTheme.Editor.Save.Error"));
                frontend::message_box(&message, Icon::Error, frontend::Buttons::Ok);
                false
            }
        }
    }

    fn preview(&mut self, context: &egui::Context, preview: &mut Preview) {
        match theme_xml::parse(&self.text, &paths::custom_themes().join(&self.name)) {
            Ok(theme) => {
                let mut look = Look::from_settings(&crate::settings::Settings {
                    bootstrapper_style: crate::settings::BootstrapperStyle::FluentDialog,
                    ..settings()
                });
                look.use_theme(theme);
                preview.open(context, look);
            }
            Err(error) => {
                let message = tf("CustomTheme.Editor.Errors.PreviewFailed", &[&error]);
                frontend::message_box(&message, Icon::Error, frontend::Buttons::Ok);
            }
        }
    }

    /// Returns whether the user wants to go back.
    pub fn ui(&mut self, ui: &mut Ui, preview: &mut Preview) -> bool {
        let mut back = false;
        ui.horizontal(|ui| {
            back = ui.add(FluentButton::new(t("Common.Navigation.Back")).glyph(glyph::BACK)).clicked();
            let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::S);
            let save = FluentButton::new(t("CustomTheme.Editor.Save")).glyph(glyph::SAVE).kind(ButtonKind::Accent);
            let clicked = ui.add_enabled(self.text != self.saved, save).clicked();
            if clicked || ui.input_mut(|i| i.consume_shortcut(&shortcut)) {
                self.save();
            }
            if ui.add(FluentButton::new(t("CustomTheme.Editor.Preview")).glyph(glyph::WINDOW)).clicked() {
                self.preview(ui.ctx(), preview);
            }
            if ui.add(FluentButton::new(t("CustomTheme.Editor.OpenThemeDirectory")).glyph(glyph::FOLDER)).clicked() {
                win::open(paths::custom_themes().join(&self.name));
            }
            if let Some((text, shown)) = &self.notice {
                if shown.elapsed() < Duration::from_secs(3) {
                    ui.label(text);
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
            }
        });
        ui.add_space(4.0);

        let dark = ui.visuals().dark_mode;
        let mut layouter = |ui: &Ui, text: &dyn TextBuffer, width: f32| {
            let mut job = highlight(text.as_str(), dark);
            job.wrap.max_width = width;
            ui.painter().layout_job(job)
        };
        ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            let editor = TextEdit::multiline(&mut self.text)
                .code_editor()
                .desired_width(f32::INFINITY)
                .desired_rows(24)
                .layouter(&mut layouter);
            ui.add_sized(ui.available_size(), editor);
        });
        back
    }
}

/// Colors for XML: comments, tags, attributes and values.
fn highlight(text: &str, dark: bool) -> LayoutJob {
    use std::sync::LazyLock;
    static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)(<!--.*?(?:-->|$))|(</?[\w.:-]+|/?>)|([\w.:-]+)(=)("[^"]*"?)"#).unwrap()
    });
    let rgb = Color32::from_rgb;
    let (plain, comment, tag, attribute, value) = if dark {
        (rgb(212, 212, 212), rgb(106, 153, 85), rgb(86, 156, 214), rgb(156, 220, 254), rgb(206, 145, 120))
    } else {
        (rgb(30, 30, 30), rgb(0, 128, 0), rgb(128, 0, 0), rgb(200, 0, 0), rgb(0, 0, 200))
    };
    let mut job = LayoutJob::default();
    let mut add = |text: &str, color| {
        if !text.is_empty() {
            job.append(text, 0.0, TextFormat::simple(FontId::monospace(13.0), color));
        }
    };
    let mut end = 0;
    for found in TOKENS.captures_iter(text) {
        let whole = found.get(0).unwrap();
        add(&text[end..whole.start()], plain);
        for (group, color) in [(1, comment), (2, tag), (3, attribute), (4, plain), (5, value)] {
            if let Some(part) = found.get(group) {
                add(part.as_str(), color);
            }
        }
        end = whole.end();
    }
    add(&text[end..], plain);
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_have_to_be_valid_folders() {
        for bad in ["", "  ", "a/b", r"a\b", "a:b", "con", "COM1", "lpt9.txt", "a.", ".."] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        for good in ["Theme", "ธีม 1", "com", "COM10", ".hidden"] {
            assert!(check_name(good).is_ok(), "{good:?}");
        }
    }

    #[test]
    fn highlighting_keeps_the_text() {
        for text in ["<a b=\"c\"/> x", "<!-- open", "<a b=\"unclosed", "ไทย <a>é</a>", ""] {
            assert_eq!(highlight(text, true).text, text);
        }
    }
}
