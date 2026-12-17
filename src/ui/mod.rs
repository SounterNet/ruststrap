//! Windows, and the look and controls that they share.

pub mod about;
pub mod bootstrapper;
mod custom_theme;
pub mod installer;
pub mod language;
pub mod menu;
pub mod settings;
pub mod theme_editor;
pub mod uninstaller;
pub mod watcher;

use std::{fs, sync::Arc};

use eframe::{
    egui::{
        self, epaint::text::VariationCoords, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions,
        FontFamily, FontId, FontTweak, IconData, Layout, Margin, Pos2, Rect, Response, RichText, Role, Sense, Stroke,
        StrokeKind, TextStyle, TextureHandle, TextureOptions, Ui, Vec2, ViewportBuilder, ViewportCommand,
        WidgetInfo,
    },
    CreationContext,
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    },
};

use crate::{
    app::PROJECT_NAME,
    locale,
    log,
    settings::{settings, BootstrapperIcon},
    win,
};

// ---- colors ----

pub struct Palette {
    pub background: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub control: Color32,
    pub control_hover: Color32,
    pub input: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_tertiary: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub danger_hover: Color32,
    pub caution: Color32,
    pub success: Color32,
}

const DARK: Palette = Palette {
    background: Color32::from_rgb(32, 32, 32),
    card: Color32::from_rgb(43, 43, 43),
    card_hover: Color32::from_rgb(50, 50, 50),
    border: Color32::from_rgb(29, 29, 29),
    control: Color32::from_rgb(55, 55, 55),
    control_hover: Color32::from_rgb(64, 64, 64),
    input: Color32::from_rgb(30, 30, 30),
    text: Color32::WHITE,
    text_secondary: Color32::from_rgb(200, 200, 200),
    text_tertiary: Color32::from_rgb(155, 155, 155),
    accent: Color32::from_rgb(232, 93, 44),
    accent_hover: Color32::from_rgb(242, 112, 60),
    on_accent: Color32::WHITE,
    danger: Color32::from_rgb(178, 44, 40),
    danger_hover: Color32::from_rgb(200, 58, 52),
    caution: Color32::from_rgb(67, 53, 25),
    success: Color32::from_rgb(57, 61, 27),
};

const LIGHT: Palette = Palette {
    background: Color32::from_rgb(243, 243, 243),
    card: Color32::from_rgb(251, 251, 251),
    card_hover: Color32::from_rgb(246, 246, 246),
    border: Color32::from_rgb(229, 229, 229),
    control: Color32::from_rgb(255, 255, 255),
    control_hover: Color32::from_rgb(245, 245, 245),
    input: Color32::from_rgb(255, 255, 255),
    text: Color32::from_rgb(26, 26, 26),
    text_secondary: Color32::from_rgb(92, 92, 92),
    text_tertiary: Color32::from_rgb(112, 112, 112),
    accent: Color32::from_rgb(196, 69, 30),
    accent_hover: Color32::from_rgb(212, 84, 42),
    on_accent: Color32::WHITE,
    danger: Color32::from_rgb(196, 43, 28),
    danger_hover: Color32::from_rgb(212, 62, 48),
    caution: Color32::from_rgb(255, 244, 206),
    success: Color32::from_rgb(223, 246, 221),
};

pub fn palette_for(dark: bool) -> &'static Palette {
    if dark {
        &DARK
    } else {
        &LIGHT
    }
}

pub fn palette(ui: &Ui) -> &'static Palette {
    palette_for(ui.visuals().dark_mode)
}

pub fn apply_theme(context: &egui::Context, dark: bool) {
    context.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    let colors = palette_for(dark);
    context.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(20.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size.y = 32.0;
        style.interaction.selectable_labels = false;

        let visuals = &mut style.visuals;
        visuals.panel_fill = colors.background;
        visuals.window_fill = colors.card;
        visuals.window_stroke = Stroke::new(1.0, colors.border);
        visuals.extreme_bg_color = colors.input;
        visuals.text_edit_bg_color = Some(colors.input);
        visuals.faint_bg_color = colors.card;
        visuals.hyperlink_color = colors.accent_hover;
        visuals.selection.bg_fill = colors.accent.gamma_multiply(0.6);
        visuals.selection.stroke = Stroke::new(1.0, colors.text);
        let outline = Stroke::new(1.0, if dark { Color32::from_rgb(70, 70, 70) } else { colors.border });
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0, outline.color);
        widgets.noninteractive.fg_stroke.color = colors.text;
        for (widget, fill) in [
            (&mut widgets.inactive, colors.control),
            (&mut widgets.hovered, colors.control_hover),
            (&mut widgets.active, colors.card),
            (&mut widgets.open, colors.control_hover),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = outline;
            widget.fg_stroke = Stroke::new(1.0, colors.text);
            widget.corner_radius = CornerRadius::same(4);
            widget.expansion = 0.0;
        }
    });
}

// ---- fonts ----

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn icon_family() -> FontFamily {
    FontFamily::Name("icons".into())
}

/// Uses the fonts of Windows itself. Those for Chinese, Japanese and Korean are
/// big, so they are only loaded if the language needs them or with `all`.
pub fn load_fonts(context: &egui::Context, all: bool) {
    let mut fonts = FontDefinitions::default();
    let folder = paths_fonts();
    let add = |fonts: &mut FontDefinitions, name: &str, files: &[&str]| -> Option<String> {
        let data = files.iter().find_map(|file| fs::read(folder.join(file)).ok())?;
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(data)));
        Some(name.to_string())
    };

    let regular = add(&mut fonts, "segoe", &["segoeui.ttf"]);
    let bold = add(&mut fonts, "segoe-semibold", &["seguisb.ttf", "segoeuib.ttf"]);
    let mono = add(&mut fonts, "consolas", &["consola.ttf"]);
    let icons = add(&mut fonts, "segoe-icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);

    // the same font as Corestrap, which fits Segoe UI better than Windows' own
    let mut add_thai = |name: &str, weight: f32| {
        let data = FontData::from_static(include_bytes!("../../assets/fonts/NotoSansThai-VariableFont.ttf"));
        let tweak = FontTweak { coords: VariationCoords::new([(b"wght", weight)]), ..Default::default() };
        fonts.font_data.insert(name.into(), Arc::new(data.tweak(tweak)));
        Some(name.to_string())
    };
    let thai = add_thai("thai", 400.0);
    let thai_bold = add_thai("thai-semibold", 600.0);
    let mut fallbacks = Vec::new();

    let language = locale::current();
    let wanted = |code: &str| all || language.starts_with(code);
    if wanted("ja") {
        fallbacks.extend(add(&mut fonts, "japanese", &["YuGothM.ttc", "YuGothR.ttc", "msgothic.ttc"]));
    }
    if wanted("zh-Hant") {
        fallbacks.extend(add(&mut fonts, "chinese-traditional", &["msjh.ttc", "msyh.ttc"]));
    }
    if wanted("zh") {
        fallbacks.extend(add(&mut fonts, "chinese", &["msyh.ttc", "simsun.ttc"]));
    }
    if wanted("ko") {
        fallbacks.extend(add(&mut fonts, "korean", &["malgun.ttf"]));
    }
    fonts.font_data.insert(
        "rubik".into(),
        Arc::new(FontData::from_static(include_bytes!("../../assets/fonts/Rubik-VariableFont_wght.ttf"))),
    );

    let defaults = fonts.families[&FontFamily::Proportional].clone();
    let default_mono = fonts.families[&FontFamily::Monospace].clone();
    let family = |first: &[&Option<String>], last: &[String]| -> Vec<String> {
        first.iter().copied().flatten().chain(&fallbacks).chain(last).cloned().collect()
    };
    fonts.families.insert(FontFamily::Proportional, family(&[&regular, &thai], &defaults));
    fonts.families.insert(FontFamily::Monospace, family(&[&mono, &thai], &default_mono));
    fonts.families.insert(semibold(), family(&[&bold, &regular, &thai_bold, &thai], &defaults));
    fonts.families.insert(icon_family(), family(&[&icons], &defaults));
    fonts.families.insert(FontFamily::Name("rubik".into()), family(&[&Some("rubik".into()), &thai], &defaults));
    context.set_fonts(fonts);
}

fn paths_fonts() -> std::path::PathBuf {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    std::path::Path::new(&windows).join("Fonts")
}

/// Glyphs in the Segoe icon fonts.
pub mod glyph {
    pub const ADD: &str = "\u{E710}";
    pub const BACK: &str = "\u{E72B}";
    pub const BRUSH: &str = "\u{E771}";
    pub const CHEVRON_RIGHT: &str = "\u{E76C}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const COPY: &str = "\u{E8C8}";
    pub const DELETE: &str = "\u{E74D}";
    pub const EDIT: &str = "\u{E70F}";
    pub const EXPORT: &str = "\u{EDE1}";
    pub const FLAG: &str = "\u{E7C1}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const FORWARD: &str = "\u{E72A}";
    pub const GAME: &str = "\u{E7FC}";
    pub const HELP: &str = "\u{E897}";
    pub const INFO: &str = "\u{E946}";
    pub const PLAY: &str = "\u{E768}";
    pub const RENAME: &str = "\u{E8AC}";
    pub const RESET: &str = "\u{E777}";
    pub const SAVE: &str = "\u{E74E}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const SHORTCUT: &str = "\u{E8A7}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const WINDOW: &str = "\u{E737}";
    pub const WRENCH: &str = "\u{E90F}";
}

// ---- windows ----

pub fn decode_image(data: &[u8]) -> Option<egui::ColorImage> {
    let image = image::load_from_memory(data).ok()?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &image))
}

pub fn load_texture(context: &egui::Context, name: &str, data: &[u8]) -> Option<TextureHandle> {
    let options = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    Some(context.load_texture(name, decode_image(data)?, options))
}

/// The contents of an .ico file that the user picked, or of one of ours.
pub fn icon_data(icon: BootstrapperIcon, custom_location: &str) -> Vec<u8> {
    if icon == BootstrapperIcon::IconCustom && !custom_location.is_empty() {
        match fs::read(custom_location) {
            Ok(data) if image::load_from_memory(&data).is_ok() => return data,
            Ok(_) => log!("Ui::IconData", "The custom icon is not a valid image"),
            Err(error) => log!("Ui::IconData", "Failed to load custom icon! {error}"),
        }
    }
    icon.bundled().1.to_vec()
}

fn window_icon(data: &[u8]) -> Option<IconData> {
    let image = image::load_from_memory(data).ok()?.to_rgba8();
    Some(IconData { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

pub fn window_builder(title: &str, size: Vec2) -> ViewportBuilder {
    let mut builder = ViewportBuilder::default().with_title(title).with_inner_size(size);
    if let Some(icon) = window_icon(BootstrapperIcon::Ruststrap.bundled().1) {
        builder = builder.with_icon(icon);
    }
    builder
}

pub fn fixed_window(title: &str, size: Vec2) -> ViewportBuilder {
    window_builder(title, size).with_resizable(false).with_maximize_button(false)
}

pub fn window_handle(source: &impl raw_window_handle::HasWindowHandle) -> Option<HWND> {
    match source.window_handle().ok()?.as_raw() {
        raw_window_handle::RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as _)),
        _ => None,
    }
}

pub fn round_corners(window: HWND) {
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &DWMWCP_ROUND as *const _ as _,
            size_of_val(&DWMWCP_ROUND) as u32,
        );
    }
}

/// Makes the title bar match the theme, which may not be that of Windows.
pub fn set_dark_title_bar(window: HWND, dark: bool) {
    let dark = dark as i32;
    unsafe {
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
    }
}

pub trait Window {
    fn ui(&mut self, ui: &mut Ui);

    /// Transparent windows have to paint their own background.
    fn is_transparent(&self) -> bool {
        false
    }
}

struct WindowApp<W>(W);

impl<W: Window> eframe::App for WindowApp<W> {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.0.ui(ui);
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        let color = if self.0.is_transparent() { Color32::TRANSPARENT } else { visuals.panel_fill };
        color.to_normalized_gamma_f32()
    }
}

/// Shows a window, and returns when it is closed.
pub fn run<W: Window + 'static>(
    builder: ViewportBuilder,
    dark: bool,
    create: impl FnOnce(&CreationContext) -> W,
) -> Result<(), String> {
    log!("Ui::Run", "Opening '{}'", builder.title.as_deref().unwrap_or_default());
    let has_position = builder.position.is_some();
    let options = eframe::NativeOptions { viewport: builder, centered: !has_position, ..Default::default() };
    let result = eframe::run_native(
        PROJECT_NAME,
        options,
        Box::new(|context| {
            load_fonts(&context.egui_ctx, false);
            apply_theme(&context.egui_ctx, dark);
            if let Some(window) = window_handle(context) {
                set_dark_title_bar(window, dark);
            }
            let window = create(context);
            log!("Ui::Run", "Window is ready");
            Ok(Box::new(WindowApp(window)))
        }),
    );
    log!("Ui::Run", "Window has closed");
    result.map_err(|error| {
        log!("Ui::Run", "Could not show the window: {error}");
        error.to_string()
    })
}

/// Same as [`run`], for windows that there is no going on without.
pub fn run_required<W: Window + 'static>(builder: ViewportBuilder, create: impl FnOnce(&CreationContext) -> W) {
    if let Err(error) = run(builder, settings().theme.is_dark(), create) {
        crate::frontend::fatal(&anyhow::anyhow!("The window could not be shown: {error}"));
    }
}

pub fn close_window(ui: &Ui) {
    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
}

// ---- controls ----

pub fn icon_text(glyph: &str, size: f32) -> RichText {
    RichText::new(glyph).font(FontId::new(size, icon_family()))
}

pub fn title(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, semibold()))
}

pub fn secondary(ui: &mut Ui, text: impl Into<String>) -> Response {
    let color = palette(ui).text_secondary;
    ui.add(egui::Label::new(RichText::new(text).color(color)).wrap())
}

/// A heading between groups of options.
pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(title(text, 20.0));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Normal,
    Accent,
    Danger,
}

pub struct FluentButton<'a> {
    text: &'a str,
    glyph: Option<&'a str>,
    kind: ButtonKind,
    min_size: Vec2,
}

impl<'a> FluentButton<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, glyph: None, kind: ButtonKind::Normal, min_size: vec2(0.0, 32.0) }
    }

    pub fn glyph(mut self, glyph: &'a str) -> Self {
        self.glyph = Some(glyph);
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn min_size(mut self, size: Vec2) -> Self {
        self.min_size = size;
        self
    }
}

impl egui::Widget for FluentButton<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let colors = palette(ui);
        let text_color = if self.kind == ButtonKind::Normal { colors.text } else { colors.on_accent };
        let font = FontId::proportional(14.0);
        let text = ui.painter().layout_no_wrap(self.text.to_string(), font, text_color);
        let glyph = self
            .glyph
            .map(|glyph| ui.painter().layout_no_wrap(glyph.into(), FontId::new(14.0, icon_family()), text_color));
        let gap = if glyph.is_some() && !self.text.is_empty() { 8.0 } else { 0.0 };
        let content = text.size().x + gap + glyph.as_ref().map_or(0.0, |g| g.size().x);
        let size = vec2(content + 24.0, text.size().y + 12.0).max(self.min_size);

        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, self.text));
        if ui.is_rect_visible(rect) {
            let hot = response.hovered() && enabled;
            let pressed = response.is_pointer_button_down_on();
            let fill = match (self.kind, hot) {
                (ButtonKind::Normal, false) => colors.control,
                (ButtonKind::Normal, true) => colors.control_hover,
                (ButtonKind::Accent, false) => colors.accent,
                (ButtonKind::Accent, true) => colors.accent_hover,
                (ButtonKind::Danger, false) => colors.danger,
                (ButtonKind::Danger, true) => colors.danger_hover,
            };
            let fill = if pressed { fill.gamma_multiply(0.85) } else { fill };
            let stroke = if response.has_focus() {
                Stroke::new(1.5, colors.text)
            } else if self.kind == ButtonKind::Normal {
                ui.visuals().widgets.inactive.bg_stroke
            } else {
                Stroke::NONE
            };
            ui.painter().rect(rect, 4.0, fill, stroke, StrokeKind::Inside);
            let mut x = rect.center().x - content / 2.0;
            if let Some(glyph) = glyph {
                let y = rect.center().y - glyph.size().y / 2.0;
                let width = glyph.size().x;
                ui.painter().galley(pos2(x, y), glyph, text_color);
                x += width + gap;
            }
            let y = rect.center().y - text.size().y / 2.0;
            ui.painter().galley(pos2(x, y), text, text_color);
        }
        response.on_hover_cursor(CursorIcon::PointingHand)
    }
}

pub fn button(ui: &mut Ui, text: &str) -> Response {
    ui.add(FluentButton::new(text))
}

pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(40.0, 20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, *on, ""));
    if ui.is_rect_visible(rect) {
        let colors = palette(ui);
        let position = ui.ctx().animate_bool_responsive(response.id, *on);
        let (fill, stroke, knob) = if *on {
            let fill = if response.hovered() { colors.accent_hover } else { colors.accent };
            (fill, Stroke::NONE, colors.on_accent)
        } else {
            (colors.input, Stroke::new(1.0, colors.text_tertiary), colors.text_secondary)
        };
        ui.painter().rect(rect, 10.0, fill, stroke, StrokeKind::Inside);
        let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, position);
        let radius = if response.hovered() { 7.0 } else { 6.0 };
        ui.painter().circle_filled(pos2(x, rect.center().y), radius, knob);
        if response.has_focus() {
            ui.painter().rect_stroke(rect.expand(2.0), 12.0, Stroke::new(1.5, colors.text), StrokeKind::Outside);
        }
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn card_frame(ui: &Ui) -> egui::Frame {
    let colors = palette(ui);
    egui::Frame::new()
        .fill(colors.card)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(16, 12))
}

/// Lays out from right to left in one row, instead of taking up all height.
pub fn row_from_right<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), 34.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add_contents).inner
}

/// A card with a name and description on the left and a control on the right.
pub fn option_card<R>(
    ui: &mut Ui,
    header: &str,
    description: &str,
    help_link: Option<&str>,
    add_control: impl FnOnce(&mut Ui) -> R,
) -> R {
    const GAP: f32 = 16.0;
    let colors = palette(ui);
    // how wide the control is has to be remembered, as the text needs to know
    // before the control is there
    let id = ui.scope_id().with(("option-card", header));
    let known_width = ui.data(|data| data.get_temp::<f32>(id));

    let width = ui.available_width();
    let text_width = (width - 2.0 * GAP - known_width.unwrap_or(200.0) - GAP).max(80.0);
    let measure = |text: String, size: f32| {
        ui.painter().layout(text, FontId::proportional(size), colors.text, text_width).size().y
    };
    let mut text_height = measure(header.to_string(), 14.0);
    if !description.is_empty() {
        text_height += 2.0 + measure(plain_text(description), 12.0);
    }
    let height = text_height.max(32.0) + 24.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    ui.painter().rect(rect, 6.0, colors.card, Stroke::new(1.0, colors.border), StrokeKind::Inside);

    let top = rect.center().y - text_height / 2.0;
    let text_rect = Rect::from_min_size(pos2(rect.left() + GAP, top), vec2(text_width, text_height));
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect).layout(Layout::top_down(Align::Min)), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.spacing_mut().interact_size.y = 0.0;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(header).size(14.0));
            if let Some(url) = help_link {
                let icon = icon_text(glyph::HELP, 13.0).color(colors.text_tertiary);
                let help = ui.add(egui::Label::new(icon).sense(Sense::click()));
                let help = help.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(locale::t("Menu.MoreInfo"));
                if help.clicked() {
                    win::open(url);
                }
            }
        });
        if !description.is_empty() {
            markdown(ui, description, 12.0, colors.text_tertiary);
        }
    });

    let control_rect = rect.shrink2(vec2(GAP, 0.0));
    let layout = Layout::right_to_left(Align::Center);
    let control = ui.scope_builder(egui::UiBuilder::new().max_rect(control_rect).layout(layout), |ui| {
        let result = add_control(ui);
        (result, ui.min_rect().width())
    });
    let (result, control_width) = control.inner;
    if known_width != Some(control_width) {
        ui.data_mut(|data| data.insert_temp(id, control_width));
        ui.ctx().request_discard("the size of a control has changed");
    }
    result
}

pub fn toggle_card(ui: &mut Ui, header: &str, description: &str, help_link: Option<&str>, on: &mut bool) -> bool {
    option_card(ui, header, description, help_link, |ui| toggle(ui, on).changed())
}

/// A card that can be clicked as a whole.
pub fn action_card(ui: &mut Ui, glyph_text: &str, header: &str, description: &str) -> Response {
    let colors = palette(ui);
    let width = ui.available_width();
    let inner = width - 32.0 - 32.0 - 24.0;
    let header = ui.painter().layout(header.into(), FontId::proportional(14.0), colors.text, inner);
    // only the text matters here, as the whole card does one thing
    let plain = plain_text(description);
    let description = ui.painter().layout(plain, FontId::proportional(12.0), colors.text_tertiary, inner);
    let height = header.size().y + 2.0 + description.size().y + 28.0;

    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, header.text()));
    if ui.is_rect_visible(rect) {
        let fill = if response.hovered() { colors.card_hover } else { colors.card };
        let stroke = if response.has_focus() { Stroke::new(1.5, colors.text) } else { Stroke::new(1.0, colors.border) };
        let painter = ui.painter();
        painter.rect(rect, 6.0, fill, stroke, StrokeKind::Inside);
        let icon_font = |size| FontId::new(size, icon_family());
        painter.text(pos2(rect.left() + 16.0, rect.center().y), Align2::LEFT_CENTER, glyph_text, icon_font(18.0), colors.text);
        painter.text(
            pos2(rect.right() - 14.0, rect.center().y),
            Align2::RIGHT_CENTER,
            glyph::CHEVRON_RIGHT,
            icon_font(11.0),
            colors.text_tertiary,
        );
        let top = rect.top() + 14.0;
        let below = top + header.size().y + 2.0;
        painter.galley(pos2(rect.left() + 48.0, top), header, colors.text);
        painter.galley(pos2(rect.left() + 48.0, below), description, colors.text_tertiary);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn combo<T: PartialEq + Copy>(
    ui: &mut Ui,
    id: &str,
    width: f32,
    selected: &mut T,
    options: impl IntoIterator<Item = (T, String)>,
) -> bool {
    let options: Vec<_> = options.into_iter().collect();
    let current = options.iter().find(|(value, _)| value == selected).map_or("", |(_, name)| name.as_str());
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).width(width).height(360.0).selected_text(current).show_ui(ui, |ui| {
        for (value, name) in &options {
            changed |= ui.selectable_value(selected, *value, name.as_str()).changed();
        }
    });
    changed
}

// ---- text with links ----

/// Splits `[text](url)` links from the text around them.
fn parse_links(text: &str) -> Vec<(&str, Option<&str>)> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let link = rest[start..].split_once(']').and_then(|(label, after)| {
            // some translations have a space in between
            let after = after.trim_start_matches(' ').strip_prefix('(')?;
            let end = after.find(')')?;
            Some((&label[1..], &after[..end], &after[end + 1..]))
        });
        let Some((label, url, after)) = link else { break };
        if start > 0 {
            parts.push((&rest[..start], None));
        }
        parts.push((label, Some(url)));
        rest = after;
    }
    if !rest.is_empty() {
        parts.push((rest, None));
    }
    parts
}

pub fn plain_text(text: &str) -> String {
    parse_links(text).into_iter().map(|(text, _)| text).collect()
}

/// Wrapping text in which links can be clicked.
pub fn markdown(ui: &mut Ui, text: &str, size: f32, color: Color32) {
    for line in text.split('\n') {
        if line.trim().is_empty() {
            ui.add_space(size * 0.8);
            continue;
        }
        let parts = parse_links(line);
        if let [(text, None)] = parts[..] {
            ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).wrap());
            continue;
        }
        // rows are at least this high, also when there is only text in them
        let row_height = std::mem::replace(&mut ui.spacing_mut().interact_size.y, 0.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (text, url) in parts {
                let text = RichText::new(text).size(size);
                match url {
                    None => {
                        ui.label(text.color(color));
                    }
                    Some(url) => {
                        if ui.link(text.color(palette(ui).accent_hover)).on_hover_text(url).clicked() {
                            win::open(url);
                        }
                    }
                }
            }
        });
        ui.spacing_mut().interact_size.y = row_height;
    }
}

pub fn text_input(ui: &mut Ui, text: &mut String, width: f32, hint: &str) -> Response {
    let hint = RichText::new(hint).color(palette(ui).text_tertiary);
    ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(width)
            .hint_text(hint)
            .margin(Margin::symmetric(10, 7))
            .align(Align2::LEFT_CENTER),
    )
}

/// An entry of the list on the left side of a window.
pub fn navigation_item(ui: &mut Ui, glyph_text: &str, text: &str, selected: bool) -> Response {
    let colors = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, selected, text));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if selected || (response.hovered() && enabled) || response.has_focus() {
            painter.rect_filled(rect, 5.0, if selected { colors.control } else { colors.card });
        }
        if selected {
            let mark = Rect::from_min_size(pos2(rect.left(), rect.center().y - 8.0), vec2(3.0, 16.0));
            painter.rect_filled(mark, 2.0, colors.accent);
        }
        let color = if selected || response.hovered() { colors.text } else { colors.text_secondary };
        let middle = |x: f32| -> Pos2 { pos2(rect.left() + x, rect.center().y) };
        painter.text(middle(14.0), Align2::LEFT_CENTER, glyph_text, FontId::new(16.0, icon_family()), color);
        let clipped = painter.with_clip_rect(rect);
        clipped.text(middle(44.0), Align2::LEFT_CENTER, text, FontId::proportional(14.0), color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A thin progress bar. `None` makes it move back and forth.
pub fn progress_bar(ui: &Ui, rect: Rect, progress: Option<f32>, fill: Color32, track: Color32, radius: f32) {
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, radius, track);
    let bar = match progress {
        Some(progress) => Rect::from_min_size(rect.min, vec2(rect.width() * progress.clamp(0.0, 1.0), rect.height())),
        None => {
            ui.ctx().request_repaint();
            let time = ui.input(|i| i.time) as f32;
            let width = rect.width() * 0.35;
            let left = rect.left() - width + (time * 0.6).fract() * (rect.width() + width);
            Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()))
        }
    };
    painter.rect_filled(bar, radius, fill);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_links_from_text() {
        assert_eq!(
            parse_links("see [this](https://a.b/) or [that](c)."),
            [("see ", None), ("this", Some("https://a.b/")), (" or ", None), ("that", Some("c")), (".", None)]
        );
        assert_eq!(parse_links("[not a link"), [("[not a link", None)]);
        assert_eq!(plain_text("a [b](c) d"), "a b d");
        assert_eq!(parse_links("[b] (c)"), [("b", Some("c"))]);
    }

    #[test]
    fn bundled_images_can_be_read() {
        for icon in BootstrapperIcon::SELECTIONS {
            assert!(decode_image(icon.bundled().1).is_some(), "{icon:?}");
        }
    }
}
