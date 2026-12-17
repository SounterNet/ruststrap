//! Shows the current game on the user's Discord profile.

use std::{
    collections::{HashMap, VecDeque},
    fs::{File, OpenOptions},
    io::{Read, Write},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    activity::{Event, Message, ServerType, Tracker},
    frontend::{self, Buttons, Icon},
    http,
    locale::t,
    log, logger,
    settings::settings,
};

/// The Discord application that Bloxstrap made. It is what provides the name
/// "Roblox" and the small Roblox logo.
const CLIENT_ID: &str = "1005469189907173486";
const RECONNECT_INTERVAL: Duration = Duration::from_secs(15);
const MAX_TEXT: usize = 128;

// ---- web APIs ----

#[derive(Deserialize)]
struct List<T> {
    data: Vec<T>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GameDetails {
    pub id: u64,
    pub name: String,
    pub creator: Creator,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Creator {
    pub name: String,
    #[serde(default)]
    pub has_verified_badge: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thumbnail {
    target_id: u64,
    image_url: Option<String>,
    #[serde(default)]
    state: String,
}

#[derive(Clone, Debug)]
pub struct Universe {
    pub details: GameDetails,
    pub icon_url: Option<String>,
}

/// Gets the names and icons of games, remembering the ones it already has.
pub fn universes(ids: &[u64]) -> Result<HashMap<u64, Universe>> {
    static CACHE: Mutex<Option<HashMap<u64, Universe>>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    let cache = cache.get_or_insert_default();

    let missing: Vec<String> = ids.iter().filter(|id| !cache.contains_key(id)).map(|id| id.to_string()).collect();
    if !missing.is_empty() {
        let missing = missing.join(",");
        let games: List<GameDetails> =
            http::get_json(&format!("https://games.roblox.com/v1/games?universeIds={missing}"))?;
        let icons: List<Thumbnail> = http::get_json(&format!(
            "https://thumbnails.roblox.com/v1/games/icons?universeIds={missing}&returnPolicy=PlaceHolder&size=128x128&format=Png&isCircular=false"
        ))?;
        for details in games.data {
            let icon_url = icons.data.iter().find(|i| i.target_id == details.id).and_then(|i| i.image_url.clone());
            cache.insert(details.id, Universe { details, icon_url });
        }
    }
    Ok(ids.iter().filter_map(|id| Some((*id, cache.get(id)?.clone()))).collect())
}

/// The text and picture to show for a Roblox account.
fn account(id: u64) -> Result<(String, Option<String>)> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct User {
        name: String,
        display_name: String,
    }
    let user: User = http::get_json(&format!("https://users.roblox.com/v1/users/{id}"))?;
    let pictures: List<Thumbnail> = http::get_json(&format!(
        "https://thumbnails.roblox.com/v1/users/avatar-headshot?userIds={id}&size=180x180&format=Png&isCircular=false"
    ))?;
    let text = format!("Playing on {} (@{})", user.display_name, user.name);
    Ok((text, pictures.data.into_iter().next().and_then(|p| p.image_url)))
}

/// Gets the address of an image asset, waiting for Roblox to render it.
fn asset_url(id: u64) -> Option<String> {
    const IDENT: &str = "Discord::AssetUrl";
    let request = json!([{
        "requestId": "0", "targetId": id, "type": "Asset", "size": "512x512", "format": "Png", "isCircular": false,
    }]);
    for attempt in 1..=5 {
        let response = http::post_json::<List<Thumbnail>>("https://thumbnails.roblox.com/v1/batch", &request);
        match response.map(|list| list.data.into_iter().next()) {
            Ok(Some(thumbnail)) if thumbnail.state != "Pending" => return thumbnail.image_url,
            Ok(_) => log!(IDENT, "{id} is still pending"),
            Err(error) => logger::error(IDENT, &error),
        }
        thread::sleep(Duration::from_millis(500 * attempt));
    }
    None
}

// ---- connection ----

struct Connection<P = File> {
    pipe: P,
    nonce: u64,
}

fn open_pipe() -> Result<File> {
    (0..10)
        .find_map(|i| OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok())
        .context("Discord is not running")
}

impl<P: Read + Write> Connection<P> {
    fn start(pipe: P) -> Result<Self> {
        let mut connection = Self { pipe, nonce: 0 };
        connection.send(0, &json!({ "v": 1, "client_id": CLIENT_ID }))?;
        let ready = connection.receive()?;
        ensure!(ready["evt"] == "READY", "Unexpected handshake response: {ready}");
        log!("Discord::Open", "Established connection with Discord RPC");
        Ok(connection)
    }

    fn send(&mut self, opcode: u32, payload: &Value) -> Result<()> {
        let payload = payload.to_string();
        let mut frame = opcode.to_le_bytes().to_vec();
        frame.extend((payload.len() as u32).to_le_bytes());
        frame.extend(payload.as_bytes());
        self.pipe.write_all(&frame)?;
        Ok(())
    }

    fn receive(&mut self) -> Result<Value> {
        loop {
            let mut header = [0u8; 8];
            self.pipe.read_exact(&mut header)?;
            let opcode = u32::from_le_bytes(header[..4].try_into()?);
            let length = u32::from_le_bytes(header[4..].try_into()?) as usize;
            ensure!(length <= 1 << 20, "Discord sent a message that is too long");
            let mut payload = vec![0u8; length];
            self.pipe.read_exact(&mut payload)?;
            let payload: Value = serde_json::from_slice(&payload)?;
            match opcode {
                1 => return Ok(payload),
                2 => bail!("Discord closed the connection: {payload}"),
                3 => self.send(4, &payload)?,
                _ => {}
            }
        }
    }

    fn set_activity(&mut self, activity: &Option<Value>) -> Result<()> {
        self.nonce += 1;
        self.send(
            1,
            &json!({
                "cmd": "SET_ACTIVITY",
                "args": { "pid": std::process::id(), "activity": activity },
                "nonce": self.nonce.to_string(),
            }),
        )?;
        let response = self.receive()?;
        if response["evt"] == "ERROR" {
            log!("Discord::SetActivity", "An RPC error occurred - {}", response["data"]["message"]);
        }
        Ok(())
    }
}

/// Keeps Discord up to date, also when it is started later or restarted.
fn connection_thread(activities: mpsc::Receiver<Option<Value>>) {
    let mut connection: Option<Connection> = None;
    let mut activity = None;
    loop {
        match activities.recv_timeout(RECONNECT_INTERVAL) {
            // only the latest one matters
            Ok(latest) => activity = activities.try_iter().last().unwrap_or(latest),
            Err(mpsc::RecvTimeoutError::Timeout) if connection.is_some() => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        if connection.is_none() {
            if activity.is_none() {
                continue;
            }
            connection = open_pipe().and_then(Connection::start).ok();
        }
        if let Some(open) = &mut connection {
            if let Err(error) = open.set_activity(&activity) {
                log!("Discord::Connection", "Lost connection to Discord RPC - {error:#}");
                connection = None;
            }
        }
    }
}

// ---- presence ----

#[derive(Clone, Debug, Default, PartialEq)]
struct Image {
    key: String,
    text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Presence {
    details: String,
    state: String,
    /// In milliseconds since 1970.
    start: Option<i64>,
    end: Option<i64>,
    large: Image,
    small: Image,
    buttons: Vec<(String, String)>,
}

impl Presence {
    fn to_json(&self) -> Value {
        let mut value = json!({
            "details": self.details,
            "state": self.state,
            "timestamps": {},
            "assets": {},
            "buttons": self.buttons.iter().map(|(label, url)| json!({ "label": label, "url": url })).collect::<Vec<_>>(),
        });
        for (name, time) in [("start", self.start), ("end", self.end)] {
            if let Some(time) = time {
                value["timestamps"][name] = time.into();
            }
        }
        for (name, image) in [("large", &self.large), ("small", &self.small)] {
            if !image.key.is_empty() {
                value["assets"][format!("{name}_image")] = image.key.clone().into();
                if !image.text.is_empty() {
                    value["assets"][format!("{name}_text")] = image.text.clone().into();
                }
            }
        }
        value
    }

    /// Applies what a game asked for through BloxstrapRPC.
    fn apply(&mut self, request: &PresenceRequest, original: &Presence, allow_small: bool, fetch: &dyn Fn(u64) -> Option<String>) {
        let set_text = |target: &mut String, text: &Option<String>, original: &String| match text {
            None => {}
            Some(text) if text == "<reset>" => *target = original.clone(),
            Some(text) if text.chars().count() > MAX_TEXT => {
                log!("Discord::Apply", "Text cannot be longer than {MAX_TEXT} characters")
            }
            Some(text) => *target = text.clone(),
        };
        set_text(&mut self.details, &request.details, &original.details);
        set_text(&mut self.state, &request.state, &original.state);

        let set_time = |target: &mut Option<i64>, time: Option<u64>| match time {
            None => {}
            Some(0) => *target = None,
            Some(seconds) => *target = i64::try_from(seconds).ok().and_then(|s| s.checked_mul(1000)),
        };
        set_time(&mut self.start, request.time_start);
        set_time(&mut self.end, request.time_end);

        let set_image = |target: &mut Image, request: &Option<ImageRequest>, original: &Image| {
            let Some(request) = request else { return };
            if request.clear {
                target.key.clear();
            } else if request.reset {
                *target = original.clone();
            } else {
                if let Some(url) = request.asset_id.and_then(fetch) {
                    target.key = url;
                }
                if let Some(text) = &request.hover_text {
                    target.text = text.clone();
                }
            }
        };
        set_image(&mut self.large, &request.large_image, &original.large);
        // the user's choice to show their account there goes first
        if allow_small {
            set_image(&mut self.small, &request.small_image, &original.small);
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PresenceRequest {
    details: Option<String>,
    state: Option<String>,
    time_start: Option<u64>,
    time_end: Option<u64>,
    small_image: Option<ImageRequest>,
    large_image: Option<ImageRequest>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ImageRequest {
    asset_id: Option<u64>,
    hover_text: Option<String>,
    clear: bool,
    reset: bool,
}

enum Command {
    Event(Event),
    SetVisible(bool),
}

/// Handles events on its own thread, as looking things up takes a while.
#[derive(Clone)]
pub struct RichPresence(mpsc::Sender<Command>);

impl RichPresence {
    pub fn start(tracker: Arc<Mutex<Tracker>>) -> Self {
        let (activities, receiver) = mpsc::channel();
        thread::spawn(move || connection_thread(receiver));

        let (sender, commands) = mpsc::channel();
        thread::spawn(move || {
            let mut worker = Worker {
                tracker,
                activities,
                current: None,
                original: Presence::default(),
                queue: VecDeque::new(),
                assets: HashMap::new(),
                visible: true,
            };
            for command in commands {
                worker.handle(command);
            }
        });
        Self(sender)
    }

    pub fn send(&self, event: Event) {
        let _ = self.0.send(Command::Event(event));
    }

    pub fn set_visible(&self, visible: bool) {
        let _ = self.0.send(Command::SetVisible(visible));
    }
}

struct Worker {
    tracker: Arc<Mutex<Tracker>>,
    activities: mpsc::Sender<Option<Value>>,
    current: Option<Presence>,
    /// What to go back to when a game asks for a reset.
    original: Presence,
    /// Messages that came in before the game's details did.
    queue: VecDeque<Message>,
    assets: HashMap<u64, Option<String>>,
    visible: bool,
}

impl Worker {
    fn handle(&mut self, command: Command) {
        const IDENT: &str = "Discord::Handle";
        match command {
            Command::SetVisible(visible) => {
                log!(IDENT, "Setting presence visibility ({visible})");
                self.visible = visible;
            }
            Command::Event(Event::Left) => {
                self.current = None;
                self.queue.clear();
            }
            Command::Event(Event::Joined) => {
                match self.load_game() {
                    Ok(presence) => self.current = presence,
                    Err(error) => {
                        logger::error(IDENT, &error);
                        let message = format!("{}\n\n{error:#}", t("ActivityWatcher.RichPresenceLoadFailed"));
                        thread::spawn(move || frontend::message_box(&message, Icon::Warning, Buttons::Ok));
                        return;
                    }
                }
                self.original = self.current.clone().unwrap_or_default();
                while let Some(message) = self.queue.pop_front() {
                    self.apply_message(&message);
                }
            }
            Command::Event(Event::Message(message)) => {
                if self.current.is_none() {
                    log!(IDENT, "Presence is not set, enqueuing message");
                    self.queue.push_back(message);
                    return;
                }
                self.apply_message(&message);
            }
            Command::Event(Event::AppOpened) => return,
        }
        let shown = self.current.as_ref().filter(|_| self.visible).map(Presence::to_json);
        let _ = self.activities.send(shown);
    }

    fn apply_message(&mut self, message: &Message) {
        let Some(current) = &mut self.current else { return };
        match message.command.as_str() {
            "SetLaunchData" => current.buttons = buttons(&self.tracker.lock().unwrap()),
            "SetRichPresence" => match serde_json::from_value::<PresenceRequest>(message.data.clone()) {
                Ok(request) => {
                    let assets = std::cell::RefCell::new(&mut self.assets);
                    let fetch = |id| assets.borrow_mut().entry(id).or_insert_with(|| asset_url(id)).clone();
                    let allow_small = !settings().show_account_on_rich_presence;
                    current.apply(&request, &self.original, allow_small, &fetch);
                }
                Err(error) => log!("Discord::ApplyMessage", "Failed to parse message! {error}"),
            },
            _ => {}
        }
    }

    /// `Ok(None)` if the player has already left again.
    fn load_game(&self) -> Result<Option<Presence>> {
        let activity = self.tracker.lock().unwrap().current.clone();
        log!("Discord::LoadGame", "Setting presence for Place ID {}", activity.place_id);

        let universe = universes(&[activity.universe_id])?
            .remove(&activity.universe_id)
            .context("Roblox has no information about this game")?;

        let mut small = Image { key: "roblox".into(), text: "Roblox".into() };
        if settings().show_account_on_rich_presence {
            let (text, picture) = account(activity.user_id)?;
            small = Image { key: picture.unwrap_or(small.key), text };
        }

        let tracker = self.tracker.lock().unwrap();
        if !tracker.in_game || tracker.current.id != activity.id {
            log!("Discord::LoadGame", "Aborting presence set because game activity has changed");
            return Ok(None);
        }

        let Universe { details: GameDetails { name, creator, .. }, icon_url } = universe;
        let state = match tracker.current.server_type {
            ServerType::Private => "In a private server".to_string(),
            ServerType::Reserved => "In a reserved server".to_string(),
            ServerType::Public if creator.has_verified_badge => format!("by {} ☑️", creator.name),
            ServerType::Public => format!("by {}", creator.name),
        };
        Ok(Some(Presence {
            // Discord wants at least two characters, so pad it with blank ones
            details: if name.chars().count() < 2 { format!("{name}\u{2800}\u{2800}\u{2800}") } else { name.clone() },
            state,
            start: tracker.session_start().map(|time| time.timestamp_millis()),
            end: None,
            large: Image { key: icon_url.unwrap_or_else(|| "roblox".into()), text: name },
            small,
            buttons: buttons(&tracker),
        }))
    }
}

fn buttons(tracker: &Tracker) -> Vec<(String, String)> {
    let activity = &tracker.current;
    let joinable = match activity.server_type {
        ServerType::Public => true,
        ServerType::Reserved => !activity.launch_data.is_empty(),
        ServerType::Private => false,
    };
    let mut buttons = Vec::new();
    if joinable && !settings().hide_rpc_buttons {
        buttons.push(("Join server".into(), activity.invite_link(true)));
    }
    buttons.push(("See game page".into(), format!("https://www.roblox.com/games/{}", activity.place_id)));
    buttons
}

#[cfg(test)]
mod tests {
    use super::*;

    fn original() -> Presence {
        Presence {
            details: "Game".into(),
            state: "by Someone".into(),
            start: Some(1000),
            large: Image { key: "icon".into(), text: "Game".into() },
            small: Image { key: "roblox".into(), text: "Roblox".into() },
            ..Default::default()
        }
    }

    fn apply(presence: &mut Presence, json: Value, allow_small: bool) {
        let request: PresenceRequest = serde_json::from_value(json).unwrap();
        presence.apply(&request, &original(), allow_small, &|id| Some(format!("url{id}")));
    }

    /// A pipe with answers that are ready, which keeps what is sent to it.
    struct FakePipe {
        answers: std::io::Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }

    impl Read for FakePipe {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.answers.read(buffer)
        }
    }

    impl Write for FakePipe {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.sent.write(data)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn frame(opcode: u32, payload: &str) -> Vec<u8> {
        [&opcode.to_le_bytes()[..], &(payload.len() as u32).to_le_bytes(), payload.as_bytes()].concat()
    }

    #[test]
    fn speaks_the_discord_protocol() {
        let answers = [
            frame(1, r#"{"cmd":"DISPATCH","evt":"READY"}"#),
            frame(3, r#"{"ping":1}"#),
            frame(1, r#"{"cmd":"SET_ACTIVITY","evt":null}"#),
            frame(2, r#"{"code":4000}"#),
        ];
        let pipe = FakePipe { answers: std::io::Cursor::new(answers.concat()), sent: Vec::new() };
        let mut connection = Connection::start(pipe).unwrap();
        connection.set_activity(&Some(original().to_json())).unwrap();

        // what was sent: a handshake, the activity, and an answer to the ping
        let mut sent = &connection.pipe.sent[..];
        let mut frames = Vec::new();
        while !sent.is_empty() {
            let opcode = u32::from_le_bytes(sent[..4].try_into().unwrap());
            let length = u32::from_le_bytes(sent[4..8].try_into().unwrap()) as usize;
            frames.push((opcode, serde_json::from_slice::<Value>(&sent[8..8 + length]).unwrap()));
            sent = &sent[8 + length..];
        }
        assert_eq!(frames.iter().map(|(opcode, _)| *opcode).collect::<Vec<_>>(), [0, 1, 4]);
        assert_eq!(frames[0].1["client_id"], CLIENT_ID);
        assert_eq!(frames[1].1["args"]["activity"]["details"], "Game");

        let closed = connection.set_activity(&None).unwrap_err();
        assert!(closed.to_string().contains("closed the connection"));
    }

    #[test]
    fn games_can_change_and_reset_presence() {
        let mut presence = original();
        let change = json!({
            "details": "Level 2", "timeStart": 0, "timeEnd": 5,
            "largeImage": { "assetId": 7, "hoverText": "Boss" }, "smallImage": { "clear": true },
        });
        apply(&mut presence, change, true);
        assert_eq!(presence.details, "Level 2");
        assert_eq!(presence.state, "by Someone");
        assert_eq!((presence.start, presence.end), (None, Some(5000)));
        assert_eq!(presence.large, Image { key: "url7".into(), text: "Boss".into() });
        assert!(presence.small.key.is_empty());

        apply(&mut presence, json!({ "details": "<reset>", "largeImage": { "reset": true } }), true);
        assert_eq!(presence.details, "Game");
        assert_eq!(presence.large, original().large);
    }

    #[test]
    fn limits_and_the_account_picture_are_respected() {
        let mut presence = original();
        apply(&mut presence, json!({ "state": "x".repeat(129), "smallImage": { "assetId": 1 } }), false);
        assert_eq!(presence, original());
    }

    #[test]
    fn json_leaves_out_what_is_not_set() {
        let mut presence = original();
        presence.small.key.clear();
        let json = presence.to_json();
        assert_eq!(json["timestamps"], json!({ "start": 1000 }));
        assert_eq!(json["assets"], json!({ "large_image": "icon", "large_text": "Game" }));
    }
}
