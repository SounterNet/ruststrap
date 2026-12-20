//! Thin wrappers around the Windows API.

use std::{
    ffi::c_void,
    mem::size_of,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use anyhow::{bail, Context, Result};
use windows::{
    core::{w, BOOL, HSTRING, Interface, PCWSTR},
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ACCESS_DENIED, ERROR_CANCELLED, HANDLE, HWND, LPARAM, WAIT_ABANDONED,
            WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
        },
        Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED, STGM_READ,
            },
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                CreateEventW, CreateMutexW, GetCurrentProcess, OpenMutexW, OpenProcess,
                ProcessMemoryPriority, ProcessPowerThrottling, ReleaseMutex, SetEvent, SetPriorityClass,
                SetProcessInformation, SetProcessWorkingSetSize, TerminateProcess, WaitForSingleObject,
                BELOW_NORMAL_PRIORITY_CLASS, INFINITE, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_LOW,
                PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                PROCESS_POWER_THROTTLING_STATE, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
                SYNCHRONIZATION_SYNCHRONIZE,
            },
        },
        UI::{
            Shell::{
                IShellLinkW, SHObjectProperties, ShellExecuteExW, ShellLink, SEE_MASK_NOCLOSEPROCESS,
                SHELLEXECUTEINFOW, SHOP_FILEPATH,
            },
            WindowsAndMessaging::{
                EnumWindows, GetWindow, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
                PostMessageW, SetForegroundWindow, SetWindowTextW, GW_OWNER, SW_HIDE, SW_SHOWNORMAL, WM_CLOSE,
            },
        },
    },
};

use crate::app::PROJECT_NAME;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ---- named objects ----

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A named mutex held by the current thread until it is dropped.
pub struct NamedMutex {
    handle: OwnedHandle,
    acquired: bool,
}

impl NamedMutex {
    /// Waits for at most `timeout`, or for ever if it is `None`.
    pub fn new(name: &str, timeout: Option<Duration>) -> Self {
        unsafe {
            let handle = CreateMutexW(None, false, &HSTRING::from(name)).unwrap_or_default();
            let timeout = timeout.map_or(INFINITE, |t| t.as_millis() as u32);
            let result = WaitForSingleObject(handle, timeout);
            let acquired = result == WAIT_OBJECT_0 || result == WAIT_ABANDONED;
            Self { handle: OwnedHandle(handle), acquired }
        }
    }

    pub fn acquired(&self) -> bool {
        self.acquired
    }

    pub fn release(&mut self) {
        if std::mem::take(&mut self.acquired) {
            unsafe {
                let _ = ReleaseMutex(self.handle.0);
            }
        }
    }
}

impl Drop for NamedMutex {
    fn drop(&mut self) {
        self.release();
    }
}

/// Makes sure that only one process does a certain thing at a time.
pub fn interprocess_lock(name: &str, timeout: Duration) -> NamedMutex {
    NamedMutex::new(&format!("{PROJECT_NAME}-{name}"), Some(timeout))
}

pub fn mutex_exists(name: &str) -> bool {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(name)) {
            Ok(handle) => {
                drop(OwnedHandle(handle));
                true
            }
            Err(_) => false,
        }
    }
}

pub struct NamedEvent(OwnedHandle);

unsafe impl Send for NamedEvent {}

impl NamedEvent {
    pub fn new(name: &str) -> Result<Self> {
        let handle = unsafe { CreateEventW(None, false, false, &HSTRING::from(name)) }?;
        Ok(Self(OwnedHandle(handle)))
    }

    pub fn set(&self) {
        unsafe {
            let _ = SetEvent(self.0 .0);
        }
    }

    pub fn wait(&self) {
        unsafe {
            WaitForSingleObject(self.0 .0, INFINITE);
        }
    }
}

// ---- processes ----

/// All running processes, as (pid, executable name).
pub fn processes() -> Vec<(u32, String)> {
    let mut list = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return list };
        let snapshot = OwnedHandle(snapshot);
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot.0, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            list.push((entry.th32ProcessID, String::from_utf16_lossy(&entry.szExeFile[..len])));
            more = Process32NextW(snapshot.0, &mut entry).is_ok();
        }
    }
    list
}

/// Finds processes by name, without the `.exe`.
pub fn processes_named(name: &str) -> Vec<u32> {
    let file = format!("{name}.exe");
    processes().into_iter().filter(|(_, exe)| exe.eq_ignore_ascii_case(&file)).map(|(pid, _)| pid).collect()
}

/// Checks on a process without holding on to it, as Roblox's anticheat objects
/// to handles that are kept open. Much cheaper than listing all processes.
pub fn process_exists(pid: u32) -> bool {
    unsafe {
        match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(handle) => WaitForSingleObject(OwnedHandle(handle).0, 0) == WAIT_TIMEOUT,
            // being refused access means that there is something to access
            Err(error) => error.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}

/// Makes this process step back for others: less processor time when that is
/// scarce, the efficient cores if there are any, and the first to give up memory.
pub fn run_in_background() {
    let memory = MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_LOW };
    let power = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    };
    unsafe {
        let process = GetCurrentProcess();
        let _ = SetPriorityClass(process, BELOW_NORMAL_PRIORITY_CLASS);
        let _ = SetProcessInformation(
            process,
            ProcessMemoryPriority,
            &memory as *const _ as _,
            size_of_val(&memory) as u32,
        );
        let _ = SetProcessInformation(
            process,
            ProcessPowerThrottling,
            &power as *const _ as _,
            size_of_val(&power) as u32,
        );
    }
}

/// Hands memory that is not being used back to Windows. What is needed later
/// comes back by itself, so this is for when there is nothing to do for a while.
pub fn release_unused_memory() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn kill_process(pid: u32) -> Result<()> {
    unsafe {
        let handle = OwnedHandle(OpenProcess(PROCESS_TERMINATE, false, pid)?);
        TerminateProcess(handle.0, 1)?;
    }
    Ok(())
}

fn top_level_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        let list = &mut *(list.0 as *mut Vec<HWND>);
        if IsWindowVisible(hwnd).as_bool() && GetWindow(hwnd, GW_OWNER).unwrap_or_default().is_invalid() {
            list.push(hwnd);
        }
        true.into()
    }
    let mut list: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

/// Asks a process to close, the same way as its X button would.
pub fn close_main_window(pid: u32) {
    for hwnd in top_level_windows() {
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == pid {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn window_title(hwnd: HWND) -> String {
    let mut buffer = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buffer) } as usize;
    String::from_utf16_lossy(&buffer[..len])
}

pub fn focus_window_titled(title: &str) {
    if let Some(hwnd) = top_level_windows().into_iter().find(|hwnd| window_title(*hwnd) == title) {
        let _ = unsafe { SetForegroundWindow(hwnd) };
    }
}

/// Changes the titles of a process's windows. `change` gets the current one, and
/// returns what to replace it with. Returns whether all changes were accepted.
pub fn retitle_windows(pid: u32, change: impl Fn(&str) -> Option<String>) -> bool {
    let mut changed_all = true;
    for hwnd in top_level_windows() {
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
        if owner != pid {
            continue;
        }
        if let Some(title) = change(&window_title(hwnd)) {
            changed_all &= unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) }.is_ok();
        }
    }
    changed_all
}

// ---- launching things ----

pub struct ShellLaunch<'a> {
    pub file: &'a str,
    pub args: &'a str,
    pub directory: Option<&'a Path>,
    pub verb: Option<&'a str>,
    pub hidden: bool,
}

/// `Ok(None)` means that the user declined the UAC prompt.
pub fn shell_launch(launch: ShellLaunch) -> Result<Option<u32>> {
    let file = HSTRING::from(launch.file);
    let args = HSTRING::from(launch.args);
    let directory = launch.directory.map(|d| HSTRING::from(d.as_os_str()));
    let verb = launch.verb.map(HSTRING::from);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        lpDirectory: directory.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        lpVerb: verb.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        nShow: if launch.hidden { SW_HIDE.0 } else { SW_SHOWNORMAL.0 },
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(e).with_context(|| format!("Could not open {}", launch.file));
        }
        if info.hProcess.is_invalid() {
            return Ok(Some(0));
        }
        let process = OwnedHandle(info.hProcess);
        Ok(Some(windows::Win32::System::Threading::GetProcessId(process.0)))
    }
}

/// Opens a website, file or folder with whatever handles it.
pub fn open(target: impl AsRef<std::ffi::OsStr>) {
    let target = target.as_ref().to_string_lossy().into_owned();
    let launch = ShellLaunch { file: &target, args: "", directory: None, verb: None, hidden: false };
    if let Err(e) = shell_launch(launch) {
        crate::logger::error("Win::Open", &e);
    }
}

pub fn show_in_explorer(path: &Path) {
    let _ = Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// Runs a command line without showing a console window.
pub fn run_hidden(program: &str, raw_args: &str) -> Result<()> {
    Command::new(program).raw_arg(raw_args).creation_flags(CREATE_NO_WINDOW).spawn()?;
    Ok(())
}

pub fn show_compatibility_settings(path: &Path) {
    let path = HSTRING::from(path.as_os_str());
    unsafe {
        let _ = SHObjectProperties(None, SHOP_FILEPATH, &path, w!("Compatibility"));
    }
}

/// Puts text on the clipboard.
pub fn copy_text(text: &str) {
    use windows::Win32::System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        Ole::CF_UNICODETEXT,
    };
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2) else { return };
        let target = GlobalLock(memory) as *mut u16;
        if target.is_null() || OpenClipboard(None).is_err() {
            return;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
        let _ = GlobalUnlock(memory);
        let _ = EmptyClipboard();
        // Windows owns the memory from here on
        let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0)));
        let _ = CloseClipboard();
    }
}

// ---- files ----

/// Free space for the current user on the drive that holds `path`.
pub fn free_disk_space(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.exists())?;
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(existing.as_os_str()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// The `ProductVersion` string in the version resource of an executable.
pub fn product_version(path: &Path) -> Option<String> {
    let path = HSTRING::from(path.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr() as *mut c_void).ok()?;

        let query = |block: &str| {
            let mut value: *mut c_void = std::ptr::null_mut();
            let mut len = 0u32;
            let found = VerQueryValueW(data.as_ptr() as *const c_void, &HSTRING::from(block), &mut value, &mut len);
            (found.as_bool() && len > 0).then_some((value as *const u16, len as usize))
        };
        let (translation, _) = query(r"\VarFileInfo\Translation")?;
        let (language, codepage) = (*translation, *translation.add(1));
        let (text, len) = query(&format!(r"\StringFileInfo\{language:04x}{codepage:04x}\ProductVersion"))?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        Some(text.trim_end_matches('\0').trim().to_string())
    }
}

/// Clears the read-only flag, which would make overwriting or deleting fail.
pub fn clear_read_only(path: &Path) {
    let Ok(metadata) = path.metadata() else { return };
    let mut permissions = metadata.permissions();
    if permissions.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        if std::fs::set_permissions(path, permissions).is_ok() {
            crate::log!("Win::ClearReadOnly", "The following file was set as read-only: {}", path.display());
        }
    }
}

// ---- shortcuts ----

pub fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

pub fn create_shortcut(target: &Path, args: &str, shortcut: &Path) -> Result<()> {
    init_com();
    if let Some(parent) = shortcut.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let target_text = HSTRING::from(target.as_os_str());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&target_text)?;
        link.SetArguments(&HSTRING::from(args))?;
        link.SetIconLocation(&target_text, 0)?;
        if let Some(directory) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(directory.as_os_str()))?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(shortcut.as_os_str()), true)?;
    }
    Ok(())
}

pub fn shortcut_target(shortcut: &Path) -> Option<PathBuf> {
    init_com();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(shortcut.as_os_str()), STGM_READ).ok()?;
        let mut buffer = [0u16; 1024];
        link.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        let len = buffer.iter().position(|&c| c == 0)?;
        Some(String::from_utf16_lossy(&buffer[..len]).into())
    }
}

/// Case-insensitive and with either kind of slash, as Windows paths are.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let normal = |path: &Path| path.to_string_lossy().to_lowercase().replace('/', "\\");
    normal(a) == normal(b)
}

/// The installed Windows version, as (major, build).
pub fn windows_version() -> Result<(u32, u32)> {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")?;
    // only exists on Windows 10 and up
    let major = key.get_value("CurrentMajorVersionNumber").unwrap_or(6u32);
    let build: String = key.get_value("CurrentBuildNumber")?;
    match build.parse() {
        Ok(build) => Ok((major, build)),
        Err(_) => bail!("Unexpected Windows build number {build}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_version_of_a_system_file() {
        let version = product_version(&crate::paths::system().join("notepad.exe"));
        assert!(version.is_some_and(|v| v.contains('.')));
    }

    #[test]
    fn finds_this_process() {
        assert!(process_exists(std::process::id()));
        // one that has ended, and one that is out of reach
        let mut child = Command::new("cmd.exe").args(["/c", "exit"]).spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        drop(child);
        assert!(!process_exists(pid));
        assert!(process_exists(4), "the System process");
    }

    #[test]
    fn named_mutex_is_visible_while_open() {
        let name = format!("ruststrap-test-{}", std::process::id());
        assert!(!mutex_exists(&name));
        let mutex = NamedMutex::new(&name, Some(Duration::ZERO));
        assert!(mutex.acquired());
        assert!(mutex_exists(&name));
        drop(mutex);
        assert!(!mutex_exists(&name));
    }

    #[test]
    fn shortcut_round_trip() {
        let path = std::env::temp_dir().join(format!("ruststrap-test-{}.lnk", std::process::id()));
        let target = crate::paths::system().join("notepad.exe");
        create_shortcut(&target, "-test", &path).unwrap();
        let found = shortcut_target(&path);
        std::fs::remove_file(&path).unwrap();
        assert!(same_path(&found.unwrap(), &target));
    }
}
