//! Message boxes and error dialogs, using the native Windows task dialog.
//! They can be shown from any thread, and block it until they are closed.

use std::{
    mem::{size_of, transmute},
    sync::atomic::{AtomicBool, Ordering},
};

use regex::Regex;
use windows::{
    core::{s, w, BOOL, HRESULT, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, S_OK, WPARAM},
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
            Threading::GetCurrentProcessId,
        },
        UI::{
            Controls::{
                TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TASKDIALOG_BUTTON, TASKDIALOG_NOTIFICATIONS,
                TDF_ALLOW_DIALOG_CANCELLATION, TDF_ENABLE_HYPERLINKS, TDF_SIZE_TO_CONTENT,
                TDF_USE_HICON_MAIN, TDN_CREATED, TDN_HYPERLINK_CLICKED, TD_ERROR_ICON,
                TD_INFORMATION_ICON, TD_WARNING_ICON,
            },
            Input::KeyboardAndMouse::GetActiveWindow,
            Shell::{SHGetStockIconInfo, SHGSI_ICON, SHSTOCKICONINFO, SIID_HELP},
            WindowsAndMessaging::{
                GetForegroundWindow, GetWindowThreadProcessId, LoadIconW, MessageBoxW, SendMessageW,
                SetForegroundWindow, ICON_BIG, MB_OK, WM_SETICON,
            },
        },
    },
};

use crate::{
    app::{self, PROJECT_NAME},
    launch_settings,
    locale::{t, tf},
    log, logger, win,
};

/// Help pages of the original project, which still apply.
pub const HELP_URL: &str = "https://corestrap.app/wiki/help/";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Information,
    Question,
    Warning,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Buttons {
    Ok,
    OkCancel,
    YesNo,
    YesNoCancel,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    None,
    Ok,
    Cancel,
    Yes,
    No,
}

pub type TaskDialogIndirectFn =
    unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut BOOL) -> HRESULT;

/// Looked up at run time, as only version 6 of the common controls has it, and
/// programs without our manifest (such as the tests) get version 5.
pub fn task_dialog_fn() -> Option<TaskDialogIndirectFn> {
    unsafe {
        let module = LoadLibraryW(w!("comctl32.dll")).ok()?;
        let function = GetProcAddress(module, s!("TaskDialogIndirect"))?;
        Some(transmute::<unsafe extern "system" fn() -> isize, TaskDialogIndirectFn>(function))
    }
}

/// Opens links that are clicked, and brings the dialog to the front.
unsafe extern "system" fn dialog_callback(
    hwnd: HWND,
    message: TASKDIALOG_NOTIFICATIONS,
    _wparam: WPARAM,
    lparam: LPARAM,
    _data: isize,
) -> HRESULT {
    if message == TDN_CREATED {
        let module = GetModuleHandleW(None).unwrap_or_default();
        if let Ok(icon) = LoadIconW(Some(module.into()), PCWSTR(1 as *const u16)) {
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(icon.0 as isize)));
        }
        let _ = SetForegroundWindow(hwnd);
    } else if message == TDN_HYPERLINK_CLICKED {
        if let Ok(url) = PCWSTR(lparam.0 as *const u16).to_string() {
            win::open(url);
        }
    }
    S_OK
}

fn replace_links(text: &str, replacement: &str) -> String {
    let regex = Regex::new(r"\[([^\]]+)\]\s?\(([^)\s]+)\)").unwrap();
    regex.replace_all(text, replacement).into_owned()
}

/// Turns `[text](url)` into the links that task dialogs understand.
fn markdown_links(text: &str) -> String {
    replace_links(text, r#"<a href="$2">$1</a>"#)
}

/// The window to attach a dialog to, if one of ours is in front.
fn owner_window() -> HWND {
    unsafe {
        let active = GetActiveWindow();
        if !active.is_invalid() {
            return active;
        }
        let front = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(front, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            front
        } else {
            HWND::default()
        }
    }
}

struct Dialog<'a> {
    heading: &'a str,
    body: &'a str,
    details: Option<&'a str>,
    icon: Icon,
    /// Button ids with their text.
    buttons: &'a [(i32, &'a str)],
}

/// Returns the id of the button that was pressed.
fn show(dialog: Dialog) -> Option<i32> {
    let title = HSTRING::from(PROJECT_NAME);
    let heading = HSTRING::from(dialog.heading);
    let body = HSTRING::from(markdown_links(dialog.body));
    let details = dialog.details.map(HSTRING::from);

    let Some(task_dialog) = task_dialog_fn() else {
        let text = replace_links(&format!("{}\n\n{}", dialog.heading, dialog.body), "$1 ($2)");
        unsafe { MessageBoxW(None, &HSTRING::from(text), &title, MB_OK) };
        return None;
    };

    let texts: Vec<HSTRING> = dialog.buttons.iter().map(|(_, text)| HSTRING::from(*text)).collect();
    let buttons: Vec<TASKDIALOG_BUTTON> = dialog
        .buttons
        .iter()
        .zip(&texts)
        .map(|((id, _), text)| TASKDIALOG_BUTTON { nButtonID: *id, pszButtonText: PCWSTR(text.as_ptr()) })
        .collect();

    let mut flags = TDF_ENABLE_HYPERLINKS | TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT;
    let icon = match dialog.icon {
        Icon::Information => TASKDIALOGCONFIG_0 { pszMainIcon: TD_INFORMATION_ICON },
        Icon::Warning => TASKDIALOGCONFIG_0 { pszMainIcon: TD_WARNING_ICON },
        Icon::Error => TASKDIALOGCONFIG_0 { pszMainIcon: TD_ERROR_ICON },
        Icon::Question => unsafe {
            // there is no question mark among the built-in task dialog icons
            let mut info = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
            let _ = SHGetStockIconInfo(SIID_HELP, SHGSI_ICON, &mut info);
            flags |= TDF_USE_HICON_MAIN;
            TASKDIALOGCONFIG_0 { hMainIcon: info.hIcon }
        },
    };

    let config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner_window(),
        dwFlags: flags,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        Anonymous1: icon,
        pszMainInstruction: if dialog.heading.is_empty() { PCWSTR::null() } else { PCWSTR(heading.as_ptr()) },
        pszContent: PCWSTR(body.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        pszExpandedInformation: details.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        pfCallback: Some(dialog_callback),
        ..Default::default()
    };
    let mut pressed = 0;
    unsafe { task_dialog(&config, &mut pressed, std::ptr::null_mut(), std::ptr::null_mut()) }.ok().ok()?;
    Some(pressed)
}

// these are the ids that Windows uses, so that Esc and the X button mean "cancel"
const ID_OK: i32 = 1;
const ID_CANCEL: i32 = 2;
const ID_YES: i32 = 6;
const ID_NO: i32 = 7;
const ID_LOG: i32 = 100;
const ID_COPY: i32 = 101;

/// Like [`message_box`], with the answer to assume when running quietly.
pub fn message_box_or(message: &str, icon: Icon, buttons: Buttons, default: Answer) -> Answer {
    log!("Frontend::MessageBox", "{message}");
    if launch_settings::get().quiet.active {
        return default;
    }
    let (ok, cancel) = ((ID_OK, t("Common.OK")), (ID_CANCEL, t("Common.Cancel")));
    let (yes, no) = ((ID_YES, t("Common.Yes")), (ID_NO, t("Common.No")));
    let list: &[(i32, &str)] = match buttons {
        Buttons::Ok => &[ok],
        Buttons::OkCancel => &[ok, cancel],
        Buttons::YesNo => &[yes, no],
        Buttons::YesNoCancel => &[yes, no, cancel],
    };
    match show(Dialog { heading: "", body: message, details: None, icon, buttons: list }) {
        Some(ID_OK) => Answer::Ok,
        Some(ID_CANCEL) => Answer::Cancel,
        Some(ID_YES) => Answer::Yes,
        Some(ID_NO) => Answer::No,
        _ => Answer::None,
    }
}

pub fn message_box(message: &str, icon: Icon, buttons: Buttons) -> Answer {
    message_box_or(message, icon, buttons, Answer::None)
}

pub fn confirm(message: &str, icon: Icon) -> bool {
    message_box(message, icon, Buttons::YesNo) == Answer::Yes
}

pub fn connectivity_dialog(title: &str, description: &str, icon: Icon, error: &anyhow::Error) {
    log!("Frontend::ConnectivityDialog", "{title}: {description}");
    if launch_settings::get().quiet.active {
        return;
    }
    let details = format!("{}\n{error:?}", t("Dialog.Connectivity.MoreInfo"));
    show(Dialog {
        heading: title,
        body: description,
        details: Some(&details),
        icon,
        buttons: &[(ID_OK, t("Common.OK"))],
    });
}

pub fn player_error_dialog() {
    let url = format!("{HELP_URL}roblox-crashes-or-does-not-launch/");
    message_box(&tf("Dialog.PlayerError.FailedLaunch", &[&url]), Icon::Error, Buttons::Ok);
}

/// Shows an error that cannot be recovered from, then ends the process.
pub fn fatal(error: &anyhow::Error) -> ! {
    static SHOWING: AtomicBool = AtomicBool::new(false);

    logger::error("Frontend::Fatal", error);

    if SHOWING.swap(true, Ordering::SeqCst) {
        // another thread is already showing one, and will end the process
        loop {
            std::thread::park();
        }
    }

    if !launch_settings::get().quiet.active {
        let body = tf("Dialog.Exception.Info.Maintenance", &[&HELP_URL, &PROJECT_NAME]);
        let heading = format!("{}\n{error}", t("Dialog.Exception.Info.1"));
        let details = format!("{}\n\n{error:?}", tf("Dialog.Exception.Version", &[&app::VERSION]));
        let log_file = logger::file_location();
        let mut buttons = vec![(ID_COPY, t("Dialog.Exception.CopyLogContents"))];
        if log_file.is_some() {
            buttons.push((ID_LOG, t("Common.OpenLogFile")));
        }
        buttons.push((ID_CANCEL, t("Common.Close")));

        match show(Dialog {
            heading: &heading,
            body: &body,
            details: Some(&details),
            icon: Icon::Error,
            buttons: &buttons,
        }) {
            Some(ID_LOG) => log_file.iter().for_each(win::open),
            Some(ID_COPY) => win::copy_text(&logger::contents()),
            _ => {}
        }
    }
    app::terminate(app::ExitCode::InstallFailure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_markdown_links() {
        assert_eq!(markdown_links("see [this](https://a.b/)"), r#"see <a href="https://a.b/">this</a>"#);
        assert_eq!(replace_links("see [this](https://a.b/).", "$1 ($2)"), "see this (https://a.b/).");
    }
}
