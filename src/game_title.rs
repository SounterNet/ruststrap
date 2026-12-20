//! Shows the name of the current game in the title bar of the Roblox window.

use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};

use crate::{activity::Tracker, discord::universes, log, win};

/// What Roblox calls its window. Any others that it opens are left alone.
const ROBLOX_TITLE: &str = "Roblox";

#[derive(Default)]
struct State {
    /// The name of the game, or `None` for the title that Roblox uses.
    wanted: Option<String>,
    /// What the window was last given, to recognize it by.
    shown: Option<String>,
}

pub struct GameTitle {
    pid: u32,
    state: Mutex<State>,
}

/// Returns the title that a window should get, if it has to change.
fn new_title(current: &str, shown: Option<&str>, wanted: Option<&str>) -> Option<String> {
    let is_main_window = current == ROBLOX_TITLE || Some(current) == shown;
    let target = wanted.unwrap_or(ROBLOX_TITLE);
    (is_main_window && current != target).then(|| target.to_string())
}

/// Puts a name on one line, as it comes from whoever made the game.
fn clean(name: &str) -> Option<String> {
    let name = name.split(|c: char| c.is_whitespace() || c.is_control()).filter(|part| !part.is_empty());
    let name = name.collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

impl GameTitle {
    pub fn new(pid: u32) -> Self {
        Self { pid, state: Mutex::default() }
    }

    fn set(&self, name: Option<String>) {
        log!("GameTitle::Set", "Title is now {:?}", name.as_deref().unwrap_or(ROBLOX_TITLE));
        self.state.lock().unwrap().wanted = name;
        self.refresh();
    }

    /// Applies the title again, for when the window was not there yet or when
    /// Roblox has changed it back.
    pub fn refresh(&self) {
        let mut state = self.state.lock().unwrap();
        if state.wanted.is_none() && state.shown.is_none() {
            return;
        }
        let changed_all = win::retitle_windows(self.pid, |current| {
            new_title(current, state.shown.as_deref(), state.wanted.as_deref())
        });
        if changed_all {
            state.shown = state.wanted.clone();
        }
    }

    pub fn clear(&self) {
        self.set(None);
    }

    /// Looks up the game that was just joined, which takes a moment.
    pub fn show_current_game(&self, tracker: &Arc<Mutex<Tracker>>) -> Result<()> {
        let activity = tracker.lock().unwrap().current.clone();
        let universe = universes(&[activity.universe_id])?
            .remove(&activity.universe_id)
            .context("Roblox has no information about this game")?;

        // still locked while setting, so that leaving cannot come in between
        let tracker = tracker.lock().unwrap();
        if tracker.in_game && tracker.current.id == activity.id {
            self.set(clean(&universe.details.name));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_joining_and_leaving() {
        let title = |current, shown, wanted| new_title(current, shown, wanted);
        assert_eq!(title("Roblox", None, Some("Crossroads")).as_deref(), Some("Crossroads"));
        assert_eq!(title("Crossroads", Some("Crossroads"), Some("Crossroads")), None);
        assert_eq!(title("Crossroads", Some("Crossroads"), Some("Other game")).as_deref(), Some("Other game"));
        assert_eq!(title("Crossroads", Some("Crossroads"), None).as_deref(), Some("Roblox"));
        assert_eq!(title("Roblox", None, None), None);
        // changed back by Roblox itself
        assert_eq!(title("Roblox", Some("Crossroads"), Some("Crossroads")).as_deref(), Some("Crossroads"));
    }

    #[test]
    fn leaves_other_windows_alone() {
        assert_eq!(new_title("Roblox Crash", None, Some("Crossroads")), None);
        assert_eq!(new_title("", Some("Crossroads"), None), None);
    }

    #[test]
    fn names_are_put_on_one_line() {
        assert_eq!(clean("  [🎃 UPD]\n Tower\tof  Hell ").as_deref(), Some("[🎃 UPD] Tower of Hell"));
        assert_eq!(clean("เกมไทย").as_deref(), Some("เกมไทย"));
        assert_eq!(clean(" \n"), None);
    }
}
