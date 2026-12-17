//! The window that shows progress while Roblox is launching, in all its styles.

use std::{sync::Arc, time::Duration};

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontFamily, FontId, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, Ui, Vec2, ViewportBuilder, ViewportCommand,
};
use windows::{
    core::{w, HRESULT, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, S_FALSE, S_OK, WPARAM},
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        UI::{
            Controls::{
                TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TASKDIALOG_BUTTON, TASKDIALOG_NOTIFICATIONS,
                TDE_MAIN_INSTRUCTION, TDF_CALLBACK_TIMER, TDF_SHOW_MARQUEE_PROGRESS_BAR, TDF_USE_HICON_MAIN,
                TDM_CLICK_BUTTON, TDM_ENABLE_BUTTON, TDM_SET_ELEMENT_TEXT, TDM_SET_MARQUEE_PROGRESS_BAR,
                TDM_SET_PROGRESS_BAR_MARQUEE, TDM_SET_PROGRESS_BAR_POS, TDM_SET_PROGRESS_BAR_RANGE,
                TDN_BUTTON_CLICKED, TDN_CREATED, TDN_TIMER,
            },
            Shell::{ITaskbarList3, TaskbarList, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NORMAL},
            WindowsAndMessaging::{
                CreateIconFromResourceEx, SendMessageW, SetForegroundWindow, HICON, LR_DEFAULTCOLOR,
            },
        },
    },
};

use crate::{
    app::PROJECT_NAME,
    bootstrapper::CancelToken,
    dialog::{DialogHandle, DialogState, Taskbar},
    frontend::{self, Buttons, Icon},
    locale::{t, tf},
    log, roblox,
    settings::{settings, BootstrapperStyle, Settings},
    theme_xml::{self, Theme},
    win,
};

use super::{custom_theme::CustomView, glyph, icon_family, palette_for, progress_bar, FluentButton, Window};

/// Shows progress until the process ends. Returns only if there is no window.
pub fn show(dialog: DialogHandle, token: Arc<CancelToken>) {
    let look = Look::from_settings(&settings());
    if look.style == BootstrapperStyle::VistaDialog {
        if show_vista(&look, &dialog) && !dialog.state().closed {
            token.cancel();
        }
        return;
    }

    let attach = dialog.clone();
    let on_cancel = token.clone();
    let builder = look.viewport();
    let dark = look.dark;
    let result = super::run(builder, dark, move |context| {
        attach.attach(&context.egui_ctx);
        let window = super::window_handle(context);
        if let Some(window) = window {
            if look.style != BootstrapperStyle::ByfronDialog && look.has_round_corners() {
                super::round_corners(window);
            }
        }
        LaunchWindow {
            view: View::new(&context.egui_ctx, look),
            dialog: attach,
            token: on_cancel,
            taskbar: window.and_then(TaskbarButton::new),
        }
    });
    // being closed by the user means cancelling, but without a window (such as
    // when there is no graphics driver) the launch can go on by itself
    if result.is_ok() && !dialog.state().closed {
        token.cancel();
    }
}

struct LaunchWindow {
    view: View,
    dialog: DialogHandle,
    token: Arc<CancelToken>,
    taskbar: Option<TaskbarButton>,
}

impl Window for LaunchWindow {
    fn ui(&mut self, ui: &mut Ui) {
        let state = self.dialog.state();
        if let Some(taskbar) = &mut self.taskbar {
            taskbar.update(&state);
        }
        if state.closed {
            super::close_window(ui);
        }
        if self.view.ui(ui, &state) {
            self.token.cancel();
        }
    }

    fn is_transparent(&self) -> bool {
        self.view.look.is_transparent()
    }
}

/// Progress on the button in the taskbar.
struct TaskbarButton {
    list: ITaskbarList3,
    window: HWND,
    shown: Option<(Taskbar, u64)>,
}

impl TaskbarButton {
    fn new(window: HWND) -> Option<Self> {
        win::init_com();
        let list: ITaskbarList3 = unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }.ok()?;
        unsafe { list.HrInit() }.ok()?;
        Some(Self { list, window, shown: None })
    }

    fn update(&mut self, state: &DialogState) {
        let value = (state.progress.unwrap_or(0.0) * 100.0) as u64;
        if self.shown == Some((state.taskbar, value)) {
            return;
        }
        self.shown = Some((state.taskbar, value));
        let flags = match state.taskbar {
            Taskbar::Indeterminate => TBPF_INDETERMINATE,
            Taskbar::Normal => TBPF_NORMAL,
            Taskbar::Error => TBPF_ERROR,
        };
        unsafe {
            let _ = self.list.SetProgressState(self.window, flags);
            if state.taskbar != Taskbar::Indeterminate {
                // an empty bar would not be visible
                let _ = self.list.SetProgressValue(self.window, value.max(1), 100);
            }
        }
    }
}

/// How the window should look, which the settings also use for the preview.
pub struct Look {
    pub style: BootstrapperStyle,
    pub title: String,
    pub icon: Vec<u8>,
    pub dark: bool,
    pub theme: Option<Theme>,
}

impl Look {
    pub fn from_settings(settings: &Settings) -> Self {
        let mut look = Self {
            style: settings.bootstrapper_style,
            title: settings.bootstrapper_title.clone(),
            icon: super::icon_data(settings.bootstrapper_icon, &settings.bootstrapper_icon_custom_location),
            dark: settings.theme.is_dark(),
            theme: None,
        };
        if look.style == BootstrapperStyle::CustomDialog {
            let theme = match &settings.selected_custom_theme {
                Some(name) => theme_xml::load(name),
                None => Err(t("CustomTheme.Errors.NoThemeSelected").to_string()),
            };
            match theme {
                Ok(theme) => look.use_theme(theme),
                Err(error) => {
                    log!("Ui::Look", "Failed to load the custom theme: {error}");
                    let message = tf("CustomTheme.Errors.SetupFailed", &[&error, &PROJECT_NAME]);
                    frontend::message_box(&message, Icon::Error, Buttons::Ok);
                    look.style = BootstrapperStyle::FluentDialog;
                }
            }
        }
        look
    }

    pub fn use_theme(&mut self, theme: Theme) {
        self.style = BootstrapperStyle::CustomDialog;
        self.dark = theme.dark.unwrap_or(self.dark);
        self.title = theme.title.clone();
        self.theme = Some(theme);
    }

    fn size(&self) -> Vec2 {
        match self.style {
            BootstrapperStyle::FluentDialog | BootstrapperStyle::FluentAeroDialog => vec2(500.0, 280.0),
            BootstrapperStyle::ClassicFluentDialog => vec2(420.0, 160.0),
            BootstrapperStyle::ByfronDialog => vec2(600.0, 400.0),
            BootstrapperStyle::ProgressDialog => vec2(520.0, 320.0),
            BootstrapperStyle::LegacyDialog2011 => vec2(362.0, 131.0),
            BootstrapperStyle::LegacyDialog2008 => vec2(311.0, 122.0),
            BootstrapperStyle::VistaDialog => vec2(0.0, 0.0),
            BootstrapperStyle::CustomDialog => {
                self.theme.as_ref().map_or(vec2(500.0, 320.0), |theme| vec2(theme.width, theme.height))
            }
        }
    }

    fn has_title_bar(&self) -> bool {
        use BootstrapperStyle::*;
        matches!(self.style, ClassicFluentDialog | LegacyDialog2011 | LegacyDialog2008)
    }

    fn is_transparent(&self) -> bool {
        matches!(self.style, BootstrapperStyle::ByfronDialog | BootstrapperStyle::FluentAeroDialog)
    }

    fn has_round_corners(&self) -> bool {
        match self.style {
            BootstrapperStyle::ProgressDialog => false,
            BootstrapperStyle::CustomDialog => self.theme.as_ref().is_some_and(|theme| theme.round_corners),
            _ => true,
        }
    }

    pub fn viewport(&self) -> ViewportBuilder {
        let mut builder = super::fixed_window(&self.title, self.size())
            .with_decorations(self.has_title_bar())
            .with_transparent(self.is_transparent());
        if let Some(icon) = super::window_icon(&self.icon) {
            builder = builder.with_icon(icon);
        }
        builder
    }
}

pub struct View {
    look: Look,
    icon: Option<TextureHandle>,
    images: Vec<TextureHandle>,
    version: String,
    custom: Option<CustomView>,
}

impl View {
    pub fn new(context: &egui::Context, look: Look) -> Self {
        let mut images = Vec::new();
        let mut load = |name: &str, data: &[u8]| images.extend(super::load_texture(context, name, data));
        match look.style {
            BootstrapperStyle::ByfronDialog => {
                let logo: &[u8] = if look.dark {
                    include_bytes!("../../assets/images/ByfronLogoDark.jpg")
                } else {
                    include_bytes!("../../assets/images/ByfronLogoLight.jpg")
                };
                load("byfron", logo);
                load("roblox", include_bytes!("../../assets/images/roblox-wordmark.png"));
            }
            BootstrapperStyle::ProgressDialog if look.dark => {
                load("cancel", include_bytes!("../../assets/images/DarkCancelButton.png"));
                load("cancel-hover", include_bytes!("../../assets/images/DarkCancelButtonHover.png"));
            }
            BootstrapperStyle::ProgressDialog => {
                load("cancel", include_bytes!("../../assets/images/CancelButton.png"));
                load("cancel-hover", include_bytes!("../../assets/images/CancelButtonHover.png"));
            }
            _ => {}
        }
        let icon = super::load_texture(context, "bootstrapper-icon", &look.icon);
        let custom = look.theme.clone().map(|theme| CustomView::new(context, theme, icon.clone(), look.dark));
        let version = roblox::PLAYER.installed_version().unwrap_or_default();
        Self { look, icon, images, version, custom }
    }

    /// Draws the window, and returns whether Cancel was clicked.
    pub fn ui(&mut self, ui: &mut Ui, state: &DialogState) -> bool {
        let rect = ui.max_rect();
        // windows without a title bar can be dragged by their background
        if !self.look.has_title_bar() {
            let background = ui.interact(rect, ui.scope_id().with("drag"), Sense::click_and_drag());
            if background.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
        }
        match self.look.style {
            BootstrapperStyle::ClassicFluentDialog => self.classic(ui, rect, state),
            BootstrapperStyle::ByfronDialog => self.byfron(ui, rect, state),
            BootstrapperStyle::ProgressDialog => self.progress(ui, rect, state),
            BootstrapperStyle::LegacyDialog2011 => self.legacy(ui, rect, state, true),
            BootstrapperStyle::LegacyDialog2008 => self.legacy(ui, rect, state, false),
            BootstrapperStyle::CustomDialog => {
                self.custom.as_mut().is_some_and(|custom| custom.ui(ui, rect, state))
            }
            _ => self.fluent(ui, rect, state),
        }
    }

    fn draw_icon(&self, ui: &Ui, rect: Rect) {
        if let Some(icon) = &self.icon {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(icon.id(), rect, uv, Color32::WHITE);
        }
    }

    fn fluent(&self, ui: &mut Ui, rect: Rect, state: &DialogState) -> bool {
        let colors = palette_for(self.look.dark);
        if self.look.style == BootstrapperStyle::FluentAeroDialog {
            let tint = if self.look.dark { (30, 30, 30) } else { (225, 225, 225) };
            let tint = Color32::from_rgba_unmultiplied(tint.0, tint.1, tint.2, 200);
            ui.painter().rect_filled(rect, 8.0, tint);
        } else {
            ui.painter().rect_filled(rect, 0.0, colors.background);
        }
        self.draw_icon(ui, Rect::from_center_size(pos2(rect.center().x, rect.top() + 86.0), Vec2::splat(80.0)));
        let font = FontId::proportional(18.0);
        let message = ui.painter().layout(state.message.clone(), font, colors.text, rect.width() - 64.0);
        let top = rect.bottom() - 92.0 - message.size().y;
        ui.painter().galley(pos2(rect.center().x - message.size().x / 2.0, top), message, colors.text);

        let bar = Rect::from_min_size(pos2(rect.left() + 32.0, rect.bottom() - 78.0), vec2(rect.width() - 64.0, 4.0));
        progress_bar(ui, bar, state.progress, colors.accent, colors.control, 2.0);
        let button = Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 34.0), vec2(120.0, 32.0));
        cancel_button(ui, button, state)
    }

    fn classic(&self, ui: &mut Ui, rect: Rect, state: &DialogState) -> bool {
        let colors = palette_for(self.look.dark);
        let footer = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 62.0), rect.max);
        ui.painter().rect_filled(rect, 0.0, colors.background);
        ui.painter().rect_filled(footer, 0.0, colors.card);
        self.draw_icon(ui, Rect::from_min_size(rect.min + vec2(16.0, 24.0), Vec2::splat(48.0)));

        let width = rect.width() - 96.0;
        let message =
            ui.painter().layout(state.message.clone(), FontId::proportional(20.0), colors.text, width);
        let at = pos2(rect.left() + 80.0, rect.top() + 44.0 - message.size().y / 2.0);
        ui.painter().galley(at, message, colors.text);
        let bar = Rect::from_min_size(pos2(rect.left() + 80.0, rect.top() + 72.0), vec2(width, 4.0));
        progress_bar(ui, bar, state.progress, colors.accent, colors.control, 2.0);

        let button = Rect::from_min_size(pos2(rect.right() - 135.0, footer.top() + 15.0), vec2(120.0, 32.0));
        cancel_button(ui, button, state)
    }

    fn byfron(&self, ui: &mut Ui, rect: Rect, state: &DialogState) -> bool {
        let gray = Color32::from_gray;
        let (background, foreground, marks, track) = if self.look.dark {
            (gray(0), gray(239), gray(255), gray(86))
        } else {
            let dark = Color32::from_rgb(57, 59, 61);
            (Color32::from_rgb(242, 244, 245), dark, dark, Color32::from_rgb(189, 190, 190))
        };
        let border = if self.look.dark { Stroke::NONE } else { Stroke::new(1.0, Color32::from_black_alpha(50)) };
        ui.painter().rect(rect, 10.0, background, border, StrokeKind::Inside);

        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        if let [byfron, roblox] = &self.images[..] {
            let logo = Rect::from_min_size(rect.min + vec2(17.0, 13.0), vec2(114.0, 108.0));
            ui.painter().image(byfron.id(), logo, uv, Color32::WHITE);
            let wordmark = Rect::from_center_size(rect.center(), vec2(300.0, 56.0));
            ui.painter().image(roblox.id(), wordmark, uv, marks);
        }

        // Roblox's own window leaves out the dots
        let message = state.message.trim_end_matches("...");
        let font = FontId::new(16.0, FontFamily::Name("rubik".into()));
        let at = pos2(rect.center().x, rect.bottom() - 74.0);
        ui.painter().text(at, Align2::CENTER_CENTER, message, font, foreground);
        let bar = Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 35.0), vec2(480.0, 12.0));
        progress_bar(ui, bar, state.progress, foreground, track, 0.0);

        let corner = pos2(rect.right() - 15.0, rect.top() + 15.0);
        if !state.cancel_enabled {
            let font = FontId::new(10.0, FontFamily::Name("rubik".into()));
            ui.painter().text(corner, Align2::RIGHT_TOP, &self.version, font, foreground);
            return false;
        }
        let button = Rect::from_min_max(pos2(corner.x - 24.0, corner.y), pos2(corner.x, corner.y + 24.0));
        let response = ui.interact(button, ui.scope_id().with("close"), Sense::click());
        let color = if response.hovered() { foreground.gamma_multiply(0.6) } else { marks };
        let font = FontId::new(16.0, icon_family());
        ui.painter().text(button.center(), Align2::CENTER_CENTER, glyph::CLOSE, font, color);
        response.on_hover_cursor(CursorIcon::PointingHand).clicked()
    }

    fn progress(&self, ui: &mut Ui, rect: Rect, state: &DialogState) -> bool {
        let rgb = Color32::from_rgb;
        let (border, background, text, cancel) = if self.look.dark {
            (rgb(25, 27, 29), rgb(35, 37, 39), Color32::WHITE, rgb(196, 197, 196))
        } else {
            (rgb(180, 180, 180), Color32::WHITE, Color32::BLACK, rgb(75, 75, 75))
        };
        ui.painter().rect(rect, 0.0, background, Stroke::new(1.0, border), StrokeKind::Inside);
        self.draw_icon(ui, Rect::from_min_size(rect.min + vec2(213.0, 67.0), Vec2::splat(92.0)));
        let at = pos2(rect.center().x, rect.top() + 209.0);
        ui.painter().text(at, Align2::CENTER_CENTER, &state.message, FontId::proportional(15.0), text);
        let bar = Rect::from_min_size(rect.min + vec2(30.0, 242.0), vec2(460.0, 20.0));
        legacy_bar(ui, bar, state.progress);

        if !state.cancel_enabled {
            return false;
        }
        let button = Rect::from_min_size(rect.min + vec2(195.0, 269.0), vec2(130.0, 44.0));
        let response = ui.interact(button, ui.scope_id().with("cancel"), Sense::click());
        if let Some(image) = self.images.get(response.hovered() as usize) {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            let area = Rect::from_center_size(button.center(), image.resolution_vec2());
            ui.painter().image(image.id(), area, uv, Color32::WHITE);
        }
        let font = FontId::proportional(16.0);
        ui.painter().text(button.center(), Align2::CENTER_CENTER, t("Common.Cancel"), font, cancel);
        response.on_hover_cursor(CursorIcon::PointingHand).clicked()
    }

    fn legacy(&self, ui: &mut Ui, rect: Rect, state: &DialogState, has_icon: bool) -> bool {
        let black = Color32::BLACK;
        ui.painter().rect_filled(rect, 0.0, Color32::from_gray(240));
        let (message, bar, button) = if has_icon {
            self.draw_icon(ui, Rect::from_min_size(rect.min + vec2(19.0, 16.0), Vec2::splat(32.0)));
            (vec2(55.0, 31.0), [58.0, 51.0, 287.0, 26.0], vec2(271.0, 87.0))
        } else {
            (vec2(12.0, 24.0), [15.0, 47.0, 281.0, 20.0], vec2(221.0, 83.0))
        };
        let font = FontId::proportional(13.0);
        let painter = ui.painter().with_clip_rect(rect);
        painter.text(rect.min + message, Align2::LEFT_CENTER, &state.message, font.clone(), black);
        let [x, y, width, height] = bar;
        legacy_bar(ui, Rect::from_min_size(rect.min + vec2(x, y), vec2(width, height)), state.progress);

        let button = Rect::from_min_size(rect.min + button, vec2(75.0, 25.0));
        let response = ui.interact(button, ui.scope_id().with("cancel"), Sense::click());
        let hot = state.cancel_enabled && response.hovered();
        let fill = if hot { Color32::from_rgb(229, 241, 251) } else { Color32::from_gray(225) };
        let edge = if hot { Color32::from_rgb(0, 120, 215) } else { Color32::from_gray(173) };
        let text = if state.cancel_enabled { black } else { Color32::from_gray(131) };
        ui.painter().rect(button, 0.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
        ui.painter().text(button.center(), Align2::CENTER_CENTER, t("Common.Cancel"), font, text);
        state.cancel_enabled && response.clicked()
    }
}

fn cancel_button(ui: &mut Ui, rect: Rect, state: &DialogState) -> bool {
    let button = FluentButton::new(t("Common.Cancel")).min_size(rect.size());
    ui.add_enabled_ui(state.cancel_enabled, |ui| ui.put(rect, button)).inner.clicked()
}

/// The green bar of Windows Forms.
fn legacy_bar(ui: &Ui, rect: Rect, progress: Option<f32>) {
    let edge = Stroke::new(1.0, Color32::from_gray(188));
    ui.painter().rect(rect, 0.0, Color32::from_gray(230), edge, StrokeKind::Inside);
    let inner = rect.shrink(1.0);
    progress_bar(ui, inner, progress, Color32::from_rgb(6, 176, 37), Color32::from_gray(230), 0.0);
}

// ---- Vista ----

const CANCEL_ID: i32 = 2;

struct VistaState {
    dialog: DialogHandle,
    shown: DialogState,
}

unsafe extern "system" fn vista_callback(
    hwnd: HWND,
    message: TASKDIALOG_NOTIFICATIONS,
    wparam: WPARAM,
    _lparam: LPARAM,
    data: isize,
) -> HRESULT {
    let state = &mut *(data as *mut VistaState);
    let send = |message: i32, wparam: usize, lparam: isize| {
        SendMessageW(hwnd, message as u32, Some(WPARAM(wparam)), Some(LPARAM(lparam)));
    };
    if message == TDN_CREATED {
        send(TDM_SET_PROGRESS_BAR_RANGE.0, 0, 1000 << 16);
        send(TDM_SET_PROGRESS_BAR_MARQUEE.0, 1, 0);
        send(TDM_ENABLE_BUTTON.0, CANCEL_ID as usize, state.shown.cancel_enabled as isize);
        let _ = SetForegroundWindow(hwnd);
    } else if message == TDN_TIMER {
        let current = state.dialog.state();
        if current.message != state.shown.message {
            let text = HSTRING::from(&current.message);
            send(TDM_SET_ELEMENT_TEXT.0, TDE_MAIN_INSTRUCTION.0 as usize, text.as_ptr() as isize);
        }
        if current.progress.is_some() != state.shown.progress.is_some() {
            let marquee = current.progress.is_none();
            send(TDM_SET_MARQUEE_PROGRESS_BAR.0, marquee as usize, 0);
            send(TDM_SET_PROGRESS_BAR_MARQUEE.0, marquee as usize, 0);
        }
        if let Some(progress) = current.progress {
            send(TDM_SET_PROGRESS_BAR_POS.0, (progress * 1000.0) as usize, 0);
        }
        if current.cancel_enabled != state.shown.cancel_enabled {
            send(TDM_ENABLE_BUTTON.0, CANCEL_ID as usize, current.cancel_enabled as isize);
        }
        let closed = current.closed;
        state.shown = current;
        if closed {
            send(TDM_CLICK_BUTTON.0, CANCEL_ID as usize, 0);
        }
    } else if message == TDN_BUTTON_CLICKED && wparam.0 as i32 == CANCEL_ID {
        let current = state.dialog.state();
        if !current.cancel_enabled && !current.closed {
            return S_FALSE;
        }
    }
    S_OK
}

/// The biggest image in an .ico file that is no larger than 64 pixels.
fn native_icon(ico: &[u8]) -> Option<HICON> {
    let count = u16::from_le_bytes(ico.get(4..6)?.try_into().ok()?) as usize;
    let best = (0..count)
        .filter_map(|i| ico.get(6 + 16 * i..22 + 16 * i))
        .filter(|entry| (1..=64).contains(&entry[0]))
        .max_by_key(|entry| entry[0])?;
    let size = u32::from_le_bytes(best[8..12].try_into().ok()?) as usize;
    let offset = u32::from_le_bytes(best[12..16].try_into().ok()?) as usize;
    let data = ico.get(offset..offset + size)?;
    unsafe { CreateIconFromResourceEx(data, true, 0x0003_0000, 0, 0, LR_DEFAULTCOLOR) }.ok()
}

/// A native task dialog. Returns whether it could be shown.
pub fn show_vista(look: &Look, dialog: &DialogHandle) -> bool {
    let Some(task_dialog) = frontend::task_dialog_fn() else { return false };
    let shown = dialog.state();
    let title = HSTRING::from(&look.title);
    let message = HSTRING::from(&shown.message);
    let mut state = VistaState { dialog: dialog.clone(), shown };
    let icon = native_icon(&look.icon);
    let cancel_text = HSTRING::from(t("Common.Cancel"));
    let cancel = TASKDIALOG_BUTTON { nButtonID: CANCEL_ID, pszButtonText: PCWSTR(cancel_text.as_ptr()) };
    let config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_USE_HICON_MAIN | TDF_SHOW_MARQUEE_PROGRESS_BAR | TDF_CALLBACK_TIMER,
        cButtons: 1,
        pButtons: &cancel,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        Anonymous1: TASKDIALOGCONFIG_0 { hMainIcon: icon.unwrap_or_default() },
        pszMainInstruction: PCWSTR(message.as_ptr()),
        pszContent: w!(""),
        pfCallback: Some(vista_callback),
        lpCallbackData: &mut state as *mut VistaState as isize,
        ..Default::default()
    };
    unsafe { task_dialog(&config, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) }.is_ok()
}

// ---- preview ----

/// Shows what a style looks like, from within another window.
#[derive(Default)]
pub struct Preview(Option<(View, DialogHandle)>);

impl Preview {
    pub fn open(&mut self, context: &egui::Context, look: Look) {
        let message = if look.style == BootstrapperStyle::ByfronDialog {
            t("Bootstrapper.StylePreview.ImageCancel")
        } else {
            t("Bootstrapper.StylePreview.TextCancel")
        };
        let dialog = DialogHandle::new(message);
        dialog.update(|state| state.cancel_enabled = true);
        if look.style == BootstrapperStyle::VistaDialog {
            show_vista(&look, &dialog);
        } else {
            self.0 = Some((View::new(context, look), dialog));
        }
    }

    pub fn show(&mut self, context: &egui::Context) {
        let Some((view, dialog)) = &mut self.0 else { return };
        let state = dialog.state();
        let id = egui::ViewportId::from_hash_of("bootstrapper-preview");
        let transparent = view.look.is_transparent();
        let closed = context.show_viewport_immediate(id, view.look.viewport(), |ui, _| {
            if transparent {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            let cancelled = view.ui(ui, &state);
            cancelled || ui.input(|i| i.viewport().close_requested())
        });
        if closed {
            self.0 = None;
        }
    }
}
