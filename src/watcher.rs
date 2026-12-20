//! Stays around while Roblox runs, to provide everything that happens in-game.
//!
//! - main thread: waits for Roblox to close, then ends this process
//! - tray thread: notification area icon and its menu
//! - log thread: follows Roblox's log and passes on what happens
//! - Discord threads: see [`crate::discord`]
//!
//! Windows are shown by another process, see [`ViewWindow`].

use std::{
    io::Write,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use base64::{prelude::BASE64_STANDARD, Engine};
use serde::{Deserialize, Serialize};

use crate::{
    activity::{self, Activity, Event, ServerType, Tracker},
    app::{terminate, ExitCode, PROJECT_NAME, VERSION},
    discord::RichPresence,
    frontend::{self, Icon},
    game_title::GameTitle,
    launch_settings,
    locale::{t, tf},
    log, logger, paths,
    settings::settings,
    tray::{Action, MenuItem, Tray},
    win,
};

/// Given to everything that is started from here, as it would otherwise get the
/// low priority of the watcher.
const NORMAL_PRIORITY_CLASS: u32 = 0x20;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum View {
    ServerInformation,
    GameHistory,
}

/// What a window needs to know, sent as a line of JSON.
#[derive(Debug, Serialize, Deserialize)]
pub struct Snapshot {
    /// Only there when the user asked for it, and not for updates.
    pub view: Option<View>,
    pub in_game: bool,
    pub current: Activity,
    pub history: Vec<Activity>,
}

/// The window for server information and the game history, as its own process.
///
/// Graphics drivers hold on to tens of megabytes after a window is closed, until
/// the process ends. The game has a better use for those.
#[derive(Default)]
struct ViewWindow(Mutex<Option<Child>>);

impl ViewWindow {
    fn send(&self, view: Option<View>, tracker: &Mutex<Tracker>) -> Result<()> {
        let line = {
            let tracker = tracker.lock().unwrap();
            let (current, history) = (tracker.current.clone(), tracker.history.clone());
            serde_json::to_string(&Snapshot { view, in_game: tracker.in_game, current, history })? + "\n"
        };
        let mut window = self.0.lock().unwrap();
        if window.as_mut().is_some_and(|child| child.try_wait().is_ok_and(|status| status.is_some())) {
            *window = None;
        }
        if window.is_none() {
            if view.is_none() {
                return Ok(());
            }
            let child = Command::new(paths::process())
                .arg("-view")
                .stdin(Stdio::piped())
                .creation_flags(NORMAL_PRIORITY_CLASS)
                .spawn()
                .context("Could not open the window")?;
            *window = Some(child);
        }
        if let Some(input) = window.as_mut().and_then(|child| child.stdin.as_mut()) {
            input.write_all(line.as_bytes())?;
            input.flush()?;
        }
        Ok(())
    }

    fn open(&self, view: View, tracker: &Mutex<Tracker>) {
        if let Err(error) = self.send(Some(view), tracker) {
            logger::error("Watcher::OpenView", &error);
        }
    }

    /// Tells the window about changes, if there is one.
    fn update(&self, tracker: &Mutex<Tracker>) {
        if let Err(error) = self.send(None, tracker) {
            logger::error("Watcher::UpdateView", &error);
        }
    }
}

pub fn run() {
    const IDENT: &str = "Watcher::Run";
    let lock = win::interprocess_lock("Watcher", Duration::ZERO);
    if !lock.acquired() {
        log!(IDENT, "Watcher instance already exists");
        terminate(ExitCode::Success);
    }
    win::run_in_background();
    let data = read_data().unwrap_or_else(|error| frontend::fatal(&error));
    let settings = settings();
    let tracking = settings.enable_activity_tracking;
    let pid = data.process_id;

    let tracker = Arc::new(Mutex::new(Tracker::default()));
    let presence =
        (tracking && settings.use_discord_rich_presence).then(|| RichPresence::start(tracker.clone()));
    let presence_visible = Arc::new(Mutex::new(true));
    let window = Arc::new(ViewWindow::default());
    let title = (tracking && settings.show_game_in_title).then(|| Arc::new(GameTitle::new(pid)));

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
        let (presence_visible, window) = (presence_visible.clone(), window.clone());
        move |action| match action {
            Action::ToggleRichPresence => {
                let mut visible = presence_visible.lock().unwrap();
                *visible = !*visible;
                if let Some(presence) = &presence {
                    presence.set_visible(*visible);
                }
            }
            Action::CopyInvite => win::copy_text(&tracker.lock().unwrap().current.invite_link(true)),
            Action::ServerInformation => window.open(View::ServerInformation, &tracker),
            Action::GameHistory => window.open(View::GameHistory, &tracker),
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
        let (tracker, tray, title) = (tracker.clone(), tray.clone(), title.clone());
        thread::spawn(move || {
            let result = activity::follow(&log_file, |line| {
                let event = tracker.lock().unwrap().read_line(line);
                if let Some(event) = event {
                    handle_event(&event, pid, &tracker, &tray);
                    if let Some(title) = &title {
                        update_title(&event, title, &tracker);
                    }
                    if matches!(event, Event::Joined | Event::Left) {
                        window.update(&tracker);
                    }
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

    // everything is set up by now, and most of that is not needed again
    thread::sleep(Duration::from_secs(3));
    win::release_unused_memory();

    wait_for_exit(&data, title.as_deref());
    if let Some(tray) = &*tray {
        tray.remove();
    }
    terminate(ExitCode::Success);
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

fn update_title(event: &Event, title: &Arc<GameTitle>, tracker: &Arc<Mutex<Tracker>>) {
    match event {
        Event::Joined => {
            let (title, tracker) = (title.clone(), tracker.clone());
            thread::spawn(move || {
                if let Err(error) = title.show_current_game(&tracker) {
                    logger::error("Watcher::UpdateTitle", &error);
                }
            });
        }
        Event::Left => title.clear(),
        _ => {}
    }
}

fn wait_for_exit(data: &WatcherData, title: Option<&GameTitle>) {
    while win::process_exists(data.process_id) {
        if let Some(title) = title {
            title.refresh();
        }
        thread::sleep(Duration::from_secs(1));
    }
    log!("Watcher::WaitForExit", "Roblox has closed");
    for pid in data.autoclose_pids.iter().flatten() {
        win::close_main_window(*pid);
    }
    if launch_settings::get().test_mode.active {
        let _ = Command::new(paths::process())
            .args(["-settings", "-testmode"])
            .creation_flags(NORMAL_PRIORITY_CLASS)
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_fit_on_one_line() {
        let activity = Activity {
            id: 2,
            root: Some(1),
            launch_data: "a\nb".into(),
            time_joined: Some(chrono::Local::now()),
            server_type: ServerType::Reserved,
            ..Default::default()
        };
        let snapshot = Snapshot {
            view: Some(View::GameHistory),
            in_game: true,
            current: activity.clone(),
            history: vec![activity.clone()],
        };
        let line = serde_json::to_string(&snapshot).unwrap();
        assert!(!line.contains('\n'));
        let read: Snapshot = serde_json::from_str(&line).unwrap();
        assert_eq!((read.view, read.in_game), (Some(View::GameHistory), true));
        assert_eq!((&read.current, &read.history[0]), (&activity, &activity));
    }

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
