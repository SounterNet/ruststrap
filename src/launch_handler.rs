//! Decides what to open, based on the command line or what the user picked.

use std::{panic::AssertUnwindSafe, thread, time::Duration};

use anyhow::{anyhow, Result};

use crate::{
    app::{terminate, ExitCode, PROJECT_NAME},
    bootstrapper::{kill_event_name, Bootstrapper},
    dialog::{DialogHandle, Taskbar},
    frontend::{self, Buttons, Icon},
    installer::{self, Installer},
    launch_settings::{self, LaunchMode},
    locale::t,
    log, paths,
    settings::settings,
    ui, watcher, win,
};

const MEDIA_FEATURE_PACK: &str = "https://support.microsoft.com/en-us/topic/media-feature-pack-list-for-windows-n-editions-c1c6fffa-d052-8338-7a79-a4bb980a700a";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NextAction {
    #[default]
    Terminate,
    LaunchSettings,
    LaunchRoblox,
    LaunchRobloxStudio,
}

pub fn process_next_action(action: NextAction, unfinished_install: bool) {
    log!("LaunchHandler::ProcessNextAction", "{action:?}");
    match action {
        NextAction::LaunchSettings => launch_settings_menu(),
        NextAction::LaunchRoblox => launch_roblox(LaunchMode::Player),
        NextAction::LaunchRobloxStudio => launch_roblox(LaunchMode::Studio),
        NextAction::Terminate if unfinished_install => terminate(ExitCode::InstallUserExit),
        NextAction::Terminate => terminate(ExitCode::Success),
    }
}

pub fn process_arguments() {
    const IDENT: &str = "LaunchHandler::ProcessArguments";
    let launch = launch_settings::get();

    // the order matters
    if launch.uninstall.active {
        log!(IDENT, "Opening uninstaller");
        launch_uninstaller();
    } else if launch.menu.active {
        log!(IDENT, "Opening settings");
        launch_settings_menu();
    } else if launch.view.active {
        log!(IDENT, "Opening a window of the watcher");
        ui::watcher::run();
    } else if launch.watcher.active {
        log!(IDENT, "Opening watcher");
        watcher::run();
    } else if launch.background_updater.active {
        log!(IDENT, "Opening background updater");
        launch_background_updater();
    } else if launch.roblox_mode != LaunchMode::None {
        log!(IDENT, "Opening bootstrapper ({:?})", launch.roblox_mode);
        launch_roblox(launch.roblox_mode);
    } else if !launch.quiet.active {
        log!(IDENT, "Opening menu");
        process_next_action(ui::menu::show(), false);
    } else {
        log!(IDENT, "Closing - quiet flag active");
        terminate(ExitCode::Success);
    }
}

pub fn launch_installer() {
    let mut lock = win::interprocess_lock("Installer", Duration::ZERO);
    if !lock.acquired() {
        frontend::message_box(t("Dialog.AlreadyRunning.Installer"), Icon::Error, Buttons::Ok);
        terminate(ExitCode::Success);
    }

    let launch = launch_settings::get();
    if launch.uninstall.active {
        frontend::message_box(t("Bootstrapper.FirstRunUninstall"), Icon::Error, Buttons::Ok);
        terminate(ExitCode::InvalidFunction);
    }

    if launch.quiet.active {
        let mut installer = Installer::default();
        if let Err(error) = installer.check_location() {
            log!("LaunchHandler::LaunchInstaller", "Cannot install here: {error}");
            terminate(ExitCode::InstallFailure);
        }
        installer.install();
        lock.release();
        process_arguments();
        return;
    }

    ui::language::show();
    let (action, finished) = ui::installer::show();
    lock.release();
    process_next_action(action, !finished);
}

fn launch_uninstaller() {
    let lock = win::interprocess_lock("Uninstaller", Duration::ZERO);
    if !lock.acquired() {
        frontend::message_box(t("Dialog.AlreadyRunning.Uninstaller"), Icon::Error, Buttons::Ok);
        terminate(ExitCode::Success);
    }

    let keep_data = if launch_settings::get().quiet.active {
        true
    } else {
        match ui::uninstaller::show() {
            Some(keep_data) => keep_data,
            None => terminate(ExitCode::Success),
        }
    };
    installer::uninstall(keep_data);
    frontend::message_box(t("Bootstrapper.SuccessfullyUninstalled"), Icon::Information, Buttons::Ok);
    installer::delete_self(keep_data);
    terminate(ExitCode::Success);
}

fn launch_settings_menu() {
    let lock = win::interprocess_lock("Settings", Duration::ZERO);
    if !lock.acquired() {
        log!("LaunchHandler::LaunchSettings", "Found an already existing menu window");
        win::focus_window_titled(t("Menu.Title"));
        terminate(ExitCode::Success);
    }

    let already_running = win::processes_named(PROJECT_NAME).len() > 1;
    ui::settings::show(already_running);
    drop(lock);

    if launch_settings::get().test_mode.active {
        launch_roblox(LaunchMode::Player);
    } else {
        terminate(ExitCode::Success);
    }
}

/// Runs a bootstrapper on this thread, showing anything that goes wrong.
fn run_bootstrapper(bootstrapper: Bootstrapper, dialog: Option<DialogHandle>) -> ! {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| bootstrapper.run()))
        .unwrap_or_else(|_| Err(anyhow!("The bootstrapper has crashed. The log file has more information.")));
    log!("LaunchHandler::RunBootstrapper", "Bootstrapper task has finished");
    if let Err(error) = result {
        if let Some(dialog) = dialog {
            dialog.update(|state| state.taskbar = Taskbar::Error);
        }
        frontend::fatal(&error);
    }
    terminate(ExitCode::Success)
}

fn launch_roblox(mode: LaunchMode) {
    const IDENT: &str = "LaunchHandler::LaunchRoblox";
    let launch = launch_settings::get();

    if !paths::system().join("mfplat.dll").exists() {
        frontend::message_box(t("Bootstrapper.WMFNotFound"), Icon::Error, Buttons::Ok);
        if !launch.quiet.active {
            win::open(MEDIA_FEATURE_PACK);
        }
        terminate(ExitCode::FileNotFound);
    }

    if settings().confirm_launches && mode != LaunchMode::Studio && win::mutex_exists("ROBLOX_singletonMutex") {
        // Roblox can hold on to the mutex for a few seconds after closing, so
        // this may ask when there is no need to
        if !frontend::confirm(t("Bootstrapper.ConfirmLaunch"), Icon::Warning) {
            terminate(ExitCode::Success);
        }
    }

    log!(IDENT, "Initializing bootstrapper");
    let dialog = (!launch.quiet.active).then(|| DialogHandle::new(t("Bootstrapper.Status.Connecting")));
    let bootstrapper = Bootstrapper::new(mode, dialog.clone(), false);
    let token = bootstrapper.token();

    let worker = {
        let dialog = dialog.clone();
        thread::spawn(move || run_bootstrapper(bootstrapper, dialog))
    };
    if let Some(dialog) = dialog {
        ui::bootstrapper::show(dialog, token);
    }
    // the worker ends the process when it is done
    let _ = worker.join();
}

fn launch_background_updater() {
    const IDENT: &str = "LaunchHandler::LaunchBackgroundUpdater";
    launch_settings::update(|launch| {
        launch.quiet.active = true;
        launch.no_launch.active = true;
    });

    let mode: Result<LaunchMode> = match launch_settings::get().background_updater.value() {
        Some("Player") => Ok(LaunchMode::Player),
        Some("Studio") => Ok(LaunchMode::Studio),
        other => Err(anyhow!("Unsupported launch mode provided ({other:?})")),
    };
    let mode = mode.unwrap_or_else(|error| frontend::fatal(&error));

    let bootstrapper = Bootstrapper::new(mode, None, true);
    let token = bootstrapper.token();
    thread::spawn(move || {
        if let Ok(event) = win::NamedEvent::new(&kill_event_name()) {
            event.wait();
            log!(IDENT, "Received close event, killing it all!");
            token.cancel();
        }
    });
    run_bootstrapper(bootstrapper, None);
}
