//! The icon in the notification area, with its menu and notifications.

use std::{
    mem::size_of,
    sync::{mpsc, Arc, Mutex},
    thread,
};

use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING,
                NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
                NOTIFY_ICON_INFOTIP_FLAGS,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadIconW, RegisterClassW,
                RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenu,
                TranslateMessage, GWLP_USERDATA, HICON, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING,
                MSG, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
                WM_RBUTTONUP, WNDCLASSW,
            },
        },
    },
};

use crate::{app::PROJECT_NAME, log};

const CALLBACK_MESSAGE: u32 = WM_APP + 1;
const ICON_ID: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ToggleRichPresence,
    GameHistory,
    CopyInvite,
    ServerInformation,
    OpenLogFile,
    CloseRoblox,
}

pub enum MenuItem {
    /// Text that cannot be clicked.
    Label(String),
    Separator,
    Button(Action, &'static str),
    Checkbox(Action, &'static str, bool),
}

struct State {
    menu: Box<dyn Fn() -> Vec<MenuItem> + Send>,
    on_action: Box<dyn Fn(Action) + Send>,
    /// What clicking the current notification does.
    on_click: Arc<Mutex<Option<Action>>>,
    taskbar_created: u32,
}

pub struct Tray {
    window: isize,
    on_click: Arc<Mutex<Option<Action>>>,
}

fn app_icon() -> HICON {
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        LoadIconW(Some(module.into()), PCWSTR(1 as *const u16)).unwrap_or_default()
    }
}

fn copy_text(target: &mut [u16], text: &str) {
    let units: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
    target[..units.len()].copy_from_slice(&units);
    target[units.len()] = 0;
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn add_icon(window: HWND) {
    let mut data = icon_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = CALLBACK_MESSAGE;
    data.hIcon = app_icon();
    copy_text(&mut data.szTip, PROJECT_NAME);
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
        log!("Tray::AddIcon", "Could not add the notification area icon");
    }
}

fn show_notification(window: HWND, title: &str, text: &str, icon: NOTIFY_ICON_INFOTIP_FLAGS) {
    let mut data = icon_data(window);
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = icon;
    copy_text(&mut data.szInfoTitle, title);
    copy_text(&mut data.szInfo, text);
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
}

fn show_menu(window: HWND, items: &[MenuItem]) -> Option<Action> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let mut actions = Vec::new();
        for item in items {
            let _ = match item {
                MenuItem::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
                MenuItem::Label(text) => AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(text)),
                MenuItem::Button(action, text) => {
                    actions.push(*action);
                    AppendMenuW(menu, MF_STRING, actions.len(), &HSTRING::from(*text))
                }
                MenuItem::Checkbox(action, text, checked) => {
                    actions.push(*action);
                    let flags = if *checked { MF_STRING | MF_CHECKED } else { MF_STRING };
                    AppendMenuW(menu, flags, actions.len(), &HSTRING::from(*text))
                }
            };
        }
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        // without this the menu stays open when clicking elsewhere
        let _ = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let picked = TrackPopupMenu(menu, flags, cursor.x, cursor.y, None, window, None);
        let _ = DestroyMenu(menu);
        actions.get((picked.0 as usize).checked_sub(1)?).copied()
    }
}

unsafe extern "system" fn window_procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *const State;
    if let Some(state) = state.as_ref() {
        if message == state.taskbar_created {
            // Explorer has restarted, and forgot about every icon
            add_icon(window);
        } else if message == CALLBACK_MESSAGE {
            let action = match lparam.0 as u32 {
                WM_RBUTTONUP => show_menu(window, &(state.menu)()),
                NIN_BALLOONUSERCLICK => state.on_click.lock().unwrap().take(),
                _ => None,
            };
            if let Some(action) = action {
                (state.on_action)(action);
            }
            return LRESULT(0);
        }
    }
    DefWindowProcW(window, message, wparam, lparam)
}

fn create_window() -> windows::core::Result<HWND> {
    unsafe {
        let module = GetModuleHandleW(None)?;
        let class = w!("RuststrapTray");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        });
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Ruststrap"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        )
    }
}

fn run_message_loop() {
    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

impl Tray {
    /// `menu` is called every time that the menu opens. `on_action` runs on the
    /// thread of the icon, which cannot respond until it returns.
    pub fn start(
        menu: impl Fn() -> Vec<MenuItem> + Send + 'static,
        on_action: impl Fn(Action) + Send + 'static,
    ) -> Option<Self> {
        let on_click = Arc::new(Mutex::new(None));
        let state = State {
            menu: Box::new(menu),
            on_action: Box::new(on_action),
            on_click: on_click.clone(),
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        };
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let Ok(window) = create_window() else { return };
            // lives as long as the window, which is until the process ends
            let state = Box::into_raw(Box::new(state));
            unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, state as isize) };
            add_icon(window);
            let _ = sender.send(window.0 as isize);
            run_message_loop();
        });
        Some(Self { window: receiver.recv().ok()?, on_click })
    }

    pub fn notify(&self, title: &str, text: &str, on_click: Option<Action>) {
        log!("Tray::Notify", "{title}: {}", text.replace('\n', "\\n"));
        *self.on_click.lock().unwrap() = on_click;
        show_notification(HWND(self.window as _), title, text, NIIF_INFO);
    }

    pub fn remove(&self) {
        let data = icon_data(HWND(self.window as _));
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
    }
}

/// Shows a warning without having a permanent icon.
pub fn balloon(title: &str, text: &str) {
    let (title, text) = (title.to_string(), text.to_string());
    thread::spawn(move || {
        if let Ok(window) = create_window() {
            add_icon(window);
            show_notification(window, &title, &text, NIIF_WARNING);
            run_message_loop();
        }
    });
}
