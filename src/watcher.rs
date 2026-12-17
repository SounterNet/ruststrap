//! Stays around while Roblox runs, to provide everything that happens in-game.
//!
//! - main thread: shows windows when asked to
//! - tray thread: notification area icon and its menu
//! - log thread: follows Roblox's log and passes on what happens
//! - Discord threads: see [`crate::discord`]
//! - process thread: waits for Roblox to close, then ends this process

use std::{
    path::PathBuf,
    process::Command,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use base64::{prelude::BASE64_STANDARD, Engine};
use serde::{Deserialize, Serialize};

use crate::{
    activity::{self, Event, ServerType, Tracker},
    app::{terminate, ExitCode, PROJECT_NAME, VERSION},
    discord::RichPresence,
    frontend::{self, Icon},
    launch_settings,
    locale::{t, tf},
    log, logger, paths,
    settings::settings,
    tray::{Action, MenuItem, Tray},
    ui, win,
};

/// Passed on from the process that launched Roblox.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WatcherData {
    pub process_id: u32,
    pub log_file: Option<PathBuf>,
    pub autoclose_pids: Option<Vec<u32>>,
}

fn read_data() -> Result<WatcherData> {
    let launch = launch_settings::get();
    let data = launch.watcher.value().context("Watcher data not specified")?;
    let data = BASE64_STANDARD.decode(data).context("Watcher data is invalid")?;
    serde_json::from_slice(&data).context("Watcher data is invalid")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    ServerInformation,
    GameHistory,
}

pub fn run() {
    const IDENT: &str = "Watcher::Run";
    let lock = win::interprocess_lock("Watcher", Duration::ZERO);
    if !lock.acquired() {
        log!(IDENT, "Watcher instance already exists");
        terminate(ExitCode::Success);
    }
    let data = read_data().unwrap_or_else(|error| frontend::fatal(&error));
    let settings = settings();
    let tracking = settings.enable_activity_tracking;
    let pid = data.process_id;

    let tracker = Arc::new(Mutex::new(Tracker::default()));
    let presence =
        (tracking && settings.use_discord_rich_presence).then(|| RichPresence::start(tracker.clone()));
    let presence_visible = Arc::new(Mutex::new(true));
    let (view_sender, views) = mpsc::channel::<View>();

    let menu = {
        let (tracker, presence_visible) = (tracker.clone(), presence_visible.clone());
        let (has_presence, has_log) = (presence.is_some(), data.log_file.is_some());
        let has_history = tracking && !settings.use_disable_app_patch;
        move || {
            let mut items = vec![MenuItem::Label(format!("{PROJECT_NAME} v{VERSION}")), MenuItem::Separator];
            if has_presence {
                let visible = *presence_visible.lock().unwrap();
                items.push(MenuItem::Checkbox(
                    Action::ToggleRichPresence,
                    t("Common.DiscordRichPresence"),
                    visible,
                ));
            }
            let tracker = tracker.lock().unwrap();
            if tracker.in_game {
                if tracker.current.server_type == ServerType::Public {
                    items.push(MenuItem::Button(Action::CopyInvite, t("ContextMenu.CopyDeeplinkInvite")));
                }
                items.push(MenuItem::Button(Action::ServerInformation, t("ContextMenu.ServerInformation.Title")));
            }
            if has_history {
                items.push(MenuItem::Button(Action::GameHistory, t("ContextMenu.GameHistory.Title")));
            }
            if tracking && has_log {
                items.push(MenuItem::Button(Action::OpenLogFile, t("Common.OpenLogFile")));
            }
            items.push(MenuItem::Button(Action::CloseRoblox, t("ContextMenu.CloseRoblox")));
            items
        }
    };

    let on_action = {
        let (tracker, presence, log_file) = (tracker.clone(), presence.clone(), data.log_file.clone());
        let presence_visible = presence_visible.clone();
        move |action| match action {
            Action::ToggleRichPresence => {
                let mut visible = presence_visible.lock().unwrap();
                *visible = !*visible;
                if let Some(presence) = &presence {
                    presence.set_visible(*visible);
                }
            }
            Action::CopyInvite => win::copy_text(&tracker.lock().unwrap().current.invite_link(true)),
            Action::ServerInformation => drop(view_sender.send(View::ServerInformation)),
            Action::GameHistory => drop(view_sender.send(View::GameHistory)),
            Action::OpenLogFile => log_file.iter().for_each(win::open),
            Action::CloseRoblox => {
                if frontend::confirm(t("ContextMenu.CloseRobloxMessage"), Icon::Warning) {
                    if let Err(error) = win::kill_process(pid) {
                        logger::error("Watcher::CloseRoblox", &error);
                    }
                }
            }
        }
    };
    let tray = Arc::new(Tray::start(menu, on_action));

    if let (true, Some(log_file)) = (tracking, data.log_file.clone()) {
        let (tracker, tray) = (tracker.clone(), tray.clone());
        thread::spawn(move || {
            let result = activity::follow(&log_file, |line| {
                let event = tracker.lock().unwrap().read_line(line);
                if let Some(event) = event {
                    handle_event(&event, pid, &tracker, &tray);
                    if let Some(presence) = &presence {
                        presence.send(event);
                    }
                }
            });
            if let Err(error) = result {
                logger::error("Watcher::Follow", &error);
            }
        });
    }

    thread::spawn(move || {
        wait_for_exit(&data);
        if let Some(tray) = &*tray {
            tray.remove();
        }
        terminate(ExitCode::Success);
    });

    let views = Arc::new(Mutex::new(views));
    loop {
        let view = views.lock().unwrap().recv();
        match view {
            Ok(view) => ui::watcher::show(view, tracker.clone(), views.clone()),
            // the tray icon could not be created, so only wait for Roblox to close
            Err(_) => thread::park(),
        }
    }
}

fn handle_event(event: &Event, pid: u32, tracker: &Arc<Mutex<Tracker>>, tray: &Arc<Option<Tray>>) {
    let settings = settings();
    match event {
        Event::AppOpened if settings.use_disable_app_patch => {
            log!("Watcher::HandleEvent", "Received desktop app exit, closing Roblox");
            win::close_main_window(pid);
        }
        Event::Joined if settings.show_server_details => {
            let activity = tracker.lock().unwrap().current.clone();
            let tray = tray.clone();
            thread::spawn(move || notify_server_location(&activity, &tray));
        }
        _ => {}
    }
}

fn notify_server_location(activity: &activity::Activity, tray: &Option<Tray>) {
    let Some(tray) = tray else { return };
    let location = activity.has_public_address().then(|| activity::server_location(&activity.machine_address)).flatten();
    let Some(location) = location else {
        let title = tf("Dialog.Connectivity.UnableToConnect", &[&"ipinfo.io"]);
        tray.notify(&title, t("ActivityWatcher.LocationQueryFailed"), None);
        return;
    };
    let title = match activity.server_type {
        ServerType::Public => t("ContextMenu.ServerInformation.Notification.Title.Public"),
        ServerType::Private => t("ContextMenu.ServerInformation.Notification.Title.Private"),
        ServerType::Reserved => t("ContextMenu.ServerInformation.Notification.Title.Reserved"),
    };
    let text = tf("ContextMenu.ServerInformation.Notification.Text", &[&location]);
    tray.notify(title, &text, Some(Action::ServerInformation));
}

fn wait_for_exit(data: &WatcherData) {
    while win::process_exists(data.process_id) {
        thread::sleep(Duration::from_secs(1));
    }
    log!("Watcher::WaitForExit", "Roblox has closed");
    for pid in data.autoclose_pids.iter().flatten() {
        win::close_main_window(*pid);
    }
    if launch_settings::get().test_mode.active {
        let _ = Command::new(paths::process()).args(["-settings", "-testmode"]).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_survives_the_command_line() {
        let data = WatcherData {
            process_id: 5,
            log_file: Some(r"C:\a b\ไทย.log".into()),
            autoclose_pids: Some(vec![1, 2]),
        };
        let text = BASE64_STANDARD.encode(serde_json::to_string(&data).unwrap());
        assert!(!text.contains(' '));
        let data: WatcherData = serde_json::from_slice(&BASE64_STANDARD.decode(text).unwrap()).unwrap();
        assert_eq!(data.log_file, Some(r"C:\a b\ไทย.log".into()));
        assert_eq!(data.autoclose_pids, Some(vec![1, 2]));
    }
}
