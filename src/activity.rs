//! Finds out which game is being played by reading Roblox's log file.

use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
    sync::{LazyLock, Mutex},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::{http, locale::t, log, logger};

// Roblox only writes these depending on log levels that it can change at any
// time, so it is best to rely on as few of them as possible.
const JOINING: &str = "[FLog::Output] ! Joining game";
const MESSAGE: &str = "[FLog::CreatorOutput] [BloxstrapRPC]";
const TELEPORTING: &str = "[FLog::UgcExperienceController] UgcExperienceController: doTeleport: joinScriptUrl";
const JOINING_UNIVERSE: &str = "[FLog::GameJoinLoadTime] Report game_join_loadtime:";
const JOINING_UDMUX: &str = "[FLog::Network] UDMUX Address = ";
const JOINED: &str = "[FLog::Network] Replicator created: ";
const DISCONNECTED: &str = "[FLog::Network] Time to disconnect replication data:";
const LEAVING: &str = "[FLog::SingleSurfaceApp] leaveUGCGameInternal";

macro_rules! pattern {
    ($name:ident, $regex:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($regex).unwrap());
    };
}
pattern!(JOINING_PATTERN, r"! Joining game '([0-9a-f\-]{36})' place ([0-9]+) at ([0-9\.]+)");
pattern!(REFERRAL_PATTERN, r"referral_page:([^,]+)");
pattern!(TELEPORT_TYPE_PATTERN, r#"JoinTypeId"%3a(\d+)%2c"#);
pattern!(UNIVERSE_PATTERN, r"universeid:([0-9]+).*userid:([0-9]+)");
pattern!(
    UDMUX_PATTERN,
    r"UDMUX Address = ([0-9\.]+), Port = [0-9]+ \| RCC Server Address = ([0-9\.]+), Port = [0-9]+"
);
pattern!(MESSAGE_PATTERN, r"\[BloxstrapRPC\] (.*)");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerType {
    #[default]
    Public,
    Private,
    Reserved,
}

impl ServerType {
    pub fn name(self) -> &'static str {
        match self {
            Self::Public => t("Enums.ServerType.Public"),
            Self::Private => t("Enums.ServerType.Private"),
            Self::Reserved => t("Enums.ServerType.Reserved"),
        }
    }
}

/// One visit to a server.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    /// Counts up, to tell visits apart.
    pub id: u32,
    /// The visit that this one is a continuation of, when teleporting between
    /// places of the same game.
    pub root: Option<u32>,
    pub universe_id: u64,
    pub place_id: u64,
    pub job_id: String,
    pub user_id: u64,
    pub machine_address: String,
    pub is_teleport: bool,
    pub server_type: ServerType,
    pub time_joined: Option<DateTime<Local>>,
    pub time_left: Option<DateTime<Local>>,
    /// Set by games through BloxstrapRPC, for people who join from an invite.
    pub launch_data: String,
}

impl Activity {
    pub fn has_public_address(&self) -> bool {
        !self.machine_address.is_empty() && !self.machine_address.starts_with("10.")
    }

    pub fn invite_link(&self, with_launch_data: bool) -> String {
        let mut link = format!("roblox://experiences/start?placeId={}", self.place_id);
        if self.server_type == ServerType::Private {
            // the log does not have the code that would be needed here
            link += "&accessCode=";
        } else {
            link += &format!("&gameInstanceId={}", self.job_id);
        }
        if with_launch_data && !self.launch_data.is_empty() {
            link += &format!("&launchData={}", http::encode(&self.launch_data));
        }
        link
    }
}

/// Sent by games that support BloxstrapRPC.
#[derive(Clone, Debug, Deserialize)]
pub struct Message {
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Clone, Debug)]
pub enum Event {
    Joined,
    Left,
    /// The player went back to Roblox's home page.
    AppOpened,
    Message(Message),
}

/// Follows the log, one line at a time.
#[derive(Default)]
pub struct Tracker {
    pub current: Activity,
    pub in_game: bool,
    /// Newest first.
    pub history: Vec<Activity>,
    next_id: u32,
    teleporting: bool,
    teleporting_to_reserved: bool,
    last_message: Option<Instant>,
}

impl Tracker {
    pub fn read_line(&mut self, line: &str) -> Option<Event> {
        const IDENT: &str = "Activity::ReadLine";
        // anything without a timestamp is the rest of a message with line breaks
        let (_, message) = line.split_once(' ')?;
        let bad_format = || log!(IDENT, "Unexpected format: {message}");

        if message.starts_with(LEAVING) {
            log!(IDENT, "User is back into the desktop app");
            if self.current.place_id != 0 && !self.in_game {
                log!(IDENT, "User appears to be leaving from a cancelled/errored join");
                self.current = Activity::default();
            }
            return Some(Event::AppOpened);
        }

        if self.in_game {
            return self.read_in_game(message);
        }

        if self.current.place_id == 0 {
            if message.starts_with(JOINING) {
                let Some(found) = JOINING_PATTERN.captures(message) else {
                    bad_format();
                    return None;
                };
                self.next_id += 1;
                self.current = Activity {
                    id: self.next_id,
                    job_id: found[1].into(),
                    place_id: found[2].parse().ok()?,
                    machine_address: found[3].into(),
                    is_teleport: std::mem::take(&mut self.teleporting),
                    server_type: if std::mem::take(&mut self.teleporting_to_reserved) {
                        ServerType::Reserved
                    } else {
                        ServerType::Public
                    },
                    ..Default::default()
                };
                log!(IDENT, "Joining Game ({}/{})", self.current.place_id, self.current.job_id);
            }
        } else if message.starts_with(JOINING_UNIVERSE) {
            let Some(found) = UNIVERSE_PATTERN.captures(message) else {
                bad_format();
                return None;
            };
            self.current.universe_id = found[1].parse().ok()?;
            self.current.user_id = found[2].parse().ok()?;

            if let Some(referral) = REFERRAL_PATTERN.captures(message) {
                let referral = referral[1].to_lowercase();
                if referral.contains("requestprivategame") || referral.contains("gamedetailpagejshybridevent") {
                    self.current.server_type = ServerType::Private;
                }
            }
            if let Some(last) = self.history.first() {
                if self.current.is_teleport && last.universe_id == self.current.universe_id {
                    self.current.root = last.root.or(Some(last.id));
                }
            }
        } else if message.starts_with(JOINING_UDMUX) {
            match UDMUX_PATTERN.captures(message) {
                Some(found) if found[2] == self.current.machine_address => {
                    self.current.machine_address = found[1].into();
                    log!(IDENT, "Server is UDMUX protected");
                }
                _ => bad_format(),
            }
        } else if message.starts_with(JOINED) {
            log!(IDENT, "Joined Game ({}/{})", self.current.place_id, self.current.job_id);
            self.in_game = true;
            self.current.time_joined = Some(Local::now());
            return Some(Event::Joined);
        }
        None
    }

    fn read_in_game(&mut self, message: &str) -> Option<Event> {
        const IDENT: &str = "Activity::ReadInGame";

        if message.starts_with(DISCONNECTED) {
            log!(IDENT, "Disconnected from Game ({}/{})", self.current.place_id, self.current.job_id);
            let mut left = std::mem::take(&mut self.current);
            left.time_left = Some(Local::now());
            self.history.insert(0, left);
            self.in_game = false;
            return Some(Event::Left);
        }
        if message.starts_with(TELEPORTING) {
            log!(IDENT, "Initiating teleport to server");
            self.teleporting = true;
            let join_type = TELEPORT_TYPE_PATTERN.captures(message).map(|found| found[1].to_string());
            // a new private game, or a specific one
            if matches!(join_type.as_deref(), Some("4" | "6")) {
                log!(IDENT, "Detected reserved server teleport");
                self.teleporting_to_reserved = true;
            }
            return None;
        }
        if message.starts_with(MESSAGE) {
            return self.read_message(&MESSAGE_PATTERN.captures(message)?[1]).map(Event::Message);
        }
        None
    }

    fn read_message(&mut self, json: &str) -> Option<Message> {
        const IDENT: &str = "Activity::ReadMessage";
        log!(IDENT, "Received message: '{json}'");

        if self.last_message.is_some_and(|time| time.elapsed() <= Duration::from_secs(1)) {
            log!(IDENT, "Dropping message as ratelimit has been hit");
            return None;
        }
        let message: Message = match serde_json::from_str(json) {
            Ok(message) => message,
            Err(error) => {
                log!(IDENT, "Failed to parse message! {error}");
                return None;
            }
        };
        if message.command.is_empty() {
            log!(IDENT, "Failed to parse message! (Command is empty)");
            return None;
        }
        if message.command == "SetLaunchData" {
            let Some(data) = message.data.as_str() else {
                log!(IDENT, "Failed to parse message! (Data is not text)");
                return None;
            };
            if data.chars().count() > 200 {
                log!(IDENT, "Data cannot be longer than 200 characters");
                return None;
            }
            self.current.launch_data = data.into();
        }
        self.last_message = Some(Instant::now());
        Some(message)
    }

    /// When the current session began, counting from before any teleports.
    pub fn session_start(&self) -> Option<DateTime<Local>> {
        self.current
            .root
            .and_then(|root| self.history.iter().find(|a| a.id == root))
            .map_or(self.current.time_joined, |root| root.time_joined)
    }

    /// The history with teleports within a game merged into one entry.
    pub fn merged_history(&self) -> Vec<Activity> {
        let mut merged: Vec<Activity> = self.history.iter().filter(|a| a.root.is_none()).cloned().collect();
        // newest first, so the first public server found is the one to rejoin
        let mut has_server = Vec::new();
        for activity in &self.history {
            let Some(root) = merged.iter_mut().find(|a| Some(a.id) == activity.root) else { continue };
            root.time_left = root.time_left.max(activity.time_left);
            if activity.server_type == ServerType::Public && !has_server.contains(&root.id) {
                root.job_id = activity.job_id.clone();
                has_server.push(root.id);
            }
        }
        merged
    }
}

/// Reads a log file for as long as the process lives.
pub fn follow(path: &Path, mut on_line: impl FnMut(&str)) -> Result<()> {
    let file = File::open(path).with_context(|| format!("Could not open {}", path.display()))?;
    log!("Activity::Follow", "Opened {}", path.display());
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        reader.read_until(b'\n', &mut line)?;
        if line.ends_with(b"\n") {
            on_line(String::from_utf8_lossy(&line).trim_end());
            line.clear();
        } else {
            // the end for now, possibly in the middle of a line
            thread::sleep(Duration::from_secs(1));
        }
    }
}

/// Looks up where a server is. Remembers failures too, to not ask again.
pub fn server_location(address: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct IpInfo {
        city: String,
        region: String,
        country: String,
    }
    static CACHE: Mutex<Option<HashMap<String, Option<String>>>> = Mutex::new(None);

    // held during the request, so that asking twice at once makes one request
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_default();
    if let Some(location) = cache.get(address) {
        return location.clone();
    }
    let location = match http::get_json::<IpInfo>(&format!("https://ipinfo.io/{address}/json")) {
        Ok(info) if info.city.is_empty() => None,
        Ok(info) if info.city == info.region => Some(format!("{}, {}", info.region, info.country)),
        Ok(info) => Some(format!("{}, {}, {}", info.city, info.region, info.country)),
        Err(error) => {
            logger::error("Activity::ServerLocation", &error);
            None
        }
    };
    cache.insert(address.into(), location.clone());
    location
}

#[cfg(test)]
mod tests {
    use super::*;

    const JOB: &str = "01234567-89ab-cdef-0123-456789abcdef";

    fn read(tracker: &mut Tracker, message: &str) -> Option<Event> {
        tracker.read_line(&format!("2026-12-16T00:00:00.000Z,1.000000,1a2b,6 {message}"))
    }

    fn join(tracker: &mut Tracker, place: u64, universe: u64) {
        read(tracker, &format!("[FLog::Output] ! Joining game '{JOB}' place {place} at 10.1.2.3"));
        let load_time = format!("[FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:{place}, universeid:{universe}, referral_page:home, userid:77, x:1");
        read(tracker, &load_time);
        let event = read(tracker, "[FLog::Network] Replicator created: x");
        assert!(matches!(event, Some(Event::Joined)));
    }

    fn leave(tracker: &mut Tracker) {
        let event = read(tracker, "[FLog::Network] Time to disconnect replication data: 0.1");
        assert!(matches!(event, Some(Event::Left)));
    }

    #[test]
    fn follows_a_join_and_a_leave() {
        let mut tracker = Tracker::default();
        join(&mut tracker, 123, 456);
        assert!(tracker.in_game);
        assert_eq!((tracker.current.place_id, tracker.current.universe_id, tracker.current.user_id), (123, 456, 77));
        assert_eq!(tracker.current.job_id, JOB);
        assert!(!tracker.current.has_public_address());
        leave(&mut tracker);
        assert!(!tracker.in_game);
        assert_eq!(tracker.history.len(), 1);
        assert_eq!(tracker.current.place_id, 0);
    }

    #[test]
    fn udmux_replaces_the_internal_address() {
        let mut tracker = Tracker::default();
        read(&mut tracker, &format!("[FLog::Output] ! Joining game '{JOB}' place 1 at 10.1.2.3"));
        read(&mut tracker, "[FLog::Network] UDMUX Address = 128.116.1.2, Port = 5 | RCC Server Address = 10.1.2.3, Port = 6");
        assert_eq!(tracker.current.machine_address, "128.116.1.2");
        assert!(tracker.current.has_public_address());
    }

    #[test]
    fn cancelled_join_is_forgotten() {
        let mut tracker = Tracker::default();
        read(&mut tracker, &format!("[FLog::Output] ! Joining game '{JOB}' place 1 at 1.2.3.4"));
        let event = read(&mut tracker, "[FLog::SingleSurfaceApp] leaveUGCGameInternal");
        assert!(matches!(event, Some(Event::AppOpened)));
        assert_eq!(tracker.current.place_id, 0);
        assert!(tracker.history.is_empty());
    }

    #[test]
    fn teleports_within_a_game_are_merged() {
        let mut tracker = Tracker::default();
        join(&mut tracker, 1, 9);
        let start = tracker.current.time_joined;
        for place in [2, 3] {
            read(&mut tracker, "[FLog::UgcExperienceController] UgcExperienceController: doTeleport: joinScriptUrl x");
            leave(&mut tracker);
            join(&mut tracker, place, 9);
            assert_eq!(tracker.session_start(), start);
        }
        leave(&mut tracker);
        join(&mut tracker, 50, 60);
        leave(&mut tracker);

        assert_eq!(tracker.history.len(), 4);
        let places: Vec<u64> = tracker.merged_history().iter().map(|a| a.place_id).collect();
        assert_eq!(places, [50, 1]);
    }

    #[test]
    fn reserved_teleport_is_recognized() {
        let mut tracker = Tracker::default();
        join(&mut tracker, 1, 9);
        read(&mut tracker, r#"[FLog::UgcExperienceController] UgcExperienceController: doTeleport: joinScriptUrl {"JoinTypeId"%3a6%2c}"#);
        leave(&mut tracker);
        join(&mut tracker, 2, 9);
        assert_eq!(tracker.current.server_type, ServerType::Reserved);
    }

    #[test]
    fn messages_are_checked_and_rate_limited() {
        let mut tracker = Tracker::default();
        join(&mut tracker, 1, 9);
        let send = |tracker: &mut Tracker, json: &str| {
            read(tracker, &format!("[FLog::CreatorOutput] [BloxstrapRPC] {json}"))
        };
        assert!(send(&mut tracker, "nonsense").is_none());
        assert!(send(&mut tracker, r#"{"data": 1}"#).is_none());
        let event = send(&mut tracker, r#"{"command": "SetLaunchData", "data": "a b"}"#);
        assert!(matches!(event, Some(Event::Message(_))));
        assert!(send(&mut tracker, r#"{"command": "SetLaunchData", "data": "c"}"#).is_none());
        let link = tracker.current.invite_link(true);
        assert_eq!(link, format!("roblox://experiences/start?placeId=1&gameInstanceId={JOB}&launchData=a%20b"));
    }
}
