//! The window that is opened from the notification area icon while in-game.
//!
//! It is a process of its own, which is told what to show by the watcher.

use std::{
    collections::HashMap,
    os::windows::process::CommandExt,
    process::Command,
    sync::{
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use anyhow::Result;
use eframe::egui::{
    self, vec2, Align, CentralPanel, Frame, Layout, Margin, RichText, ScrollArea, TextureHandle, Ui, Vec2,
    ViewportCommand,
};

use crate::{
    activity::{server_location, Activity, ServerType, Tracker},
    app::{terminate, ExitCode},
    discord::{universes, Universe},
    http,
    locale::{self, t},
    logger, performance,
    roblox::PLAYER,
    settings::settings,
    watcher::{Snapshot, View},
    win,
};

use super::{card_frame, glyph, palette, secondary, title, FluentButton, Window};

/// Something that is looked up on another thread.
enum Loading<T> {
    Pending,
    Done(T),
}

type Shared<T> = Arc<Mutex<Loading<T>>>;

fn load<T: Send + 'static>(context: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Shared<T> {
    let result = Arc::new(Mutex::new(Loading::Pending));
    let (target, context) = (result.clone(), context.clone());
    thread::spawn(move || {
        let value = work();
        *target.lock().unwrap() = Loading::Done(value);
        context.request_repaint();
    });
    result
}

struct HistoryEntry {
    activity: Activity,
    universe: Option<Universe>,
    icon: Option<TextureHandle>,
}

struct WatcherWindow {
    view: View,
    tracker: Arc<Mutex<Tracker>>,
    views: Receiver<View>,
    location: Option<(u32, Shared<Option<String>>)>,
    history: Option<(usize, Shared<Result<Vec<HistoryEntry>, String>>)>,
}

fn window_title(view: View) -> &'static str {
    match view {
        View::ServerInformation => t("ContextMenu.ServerInformation.Title"),
        View::GameHistory => t("ContextMenu.GameHistory.Title"),
    }
}

fn window_size(view: View) -> Vec2 {
    match view {
        View::ServerInformation => vec2(440.0, 210.0),
        View::GameHistory => vec2(580.0, 460.0),
    }
}

/// Shows what the watcher asks for through the standard input.
pub fn run() {
    let tracker = Arc::new(Mutex::new(Tracker::default()));
    let (sender, views) = mpsc::channel();
    let target = tracker.clone();
    thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(|line| line.ok()) {
            let Ok(snapshot) = serde_json::from_str::<Snapshot>(&line) else { continue };
            {
                let mut tracker = target.lock().unwrap();
                tracker.in_game = snapshot.in_game;
                tracker.current = snapshot.current;
                tracker.history = snapshot.history;
            }
            if let Some(view) = snapshot.view {
                let _ = sender.send(view);
            }
        }
        // the watcher has ended, which it does along with the game
        terminate(ExitCode::Success);
    });
    let Ok(view) = views.recv() else { return };
    let builder = super::window_builder(window_title(view), window_size(view));
    let dark = settings().theme.is_dark();
    let _ = super::run(builder, dark, |_| WatcherWindow { view, tracker, views, location: None, history: None });
}

impl Window for WatcherWindow {
    fn ui(&mut self, ui: &mut Ui) {
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        let requested = self.views.try_iter().last();
        if let Some(view) = requested {
            self.view = view;
            for command in [
                ViewportCommand::Title(window_title(view).into()),
                ViewportCommand::InnerSize(window_size(view)),
                ViewportCommand::Focus,
            ] {
                ui.ctx().send_viewport_cmd(command);
            }
        }
        let frame = Frame::new().fill(palette(ui).background).inner_margin(Margin::same(16));
        CentralPanel::default().frame(frame).show(ui, |ui| match self.view {
            View::ServerInformation => self.server_information(ui),
            View::GameHistory => self.game_history(ui),
        });
    }
}

impl WatcherWindow {
    fn server_information(&mut self, ui: &mut Ui) {
        let (activity, in_game) = {
            let tracker = self.tracker.lock().unwrap();
            (tracker.current.clone(), tracker.in_game)
        };
        if !in_game {
            super::close_window(ui);
            return;
        }
        let mut rows = vec![
            (t("ContextMenu.ServerInformation.Type"), activity.server_type.name().to_string()),
            (t("ContextMenu.ServerInformation.InstanceId"), activity.job_id.clone()),
        ];
        if settings().show_server_details {
            if self.location.as_ref().is_none_or(|(id, _)| *id != activity.id) {
                let (address, is_public) = (activity.machine_address.clone(), activity.has_public_address());
                let location = load(ui.ctx(), move || is_public.then(|| server_location(&address)).flatten());
                self.location = Some((activity.id, location));
            }
            let location = match self.location.as_ref().map(|(_, l)| l.lock().unwrap()).as_deref() {
                Some(Loading::Done(Some(location))) => location.clone(),
                Some(Loading::Done(None)) => t("Common.NotAvailable").into(),
                _ => t("Common.Loading").into(),
            };
            rows.push((t("ContextMenu.ServerInformation.Location"), location));
        }
        ui.label(title(t("ContextMenu.ServerInformation.Title"), 20.0));
        egui::Grid::new("server").num_columns(2).spacing(vec2(24.0, 6.0)).show(ui, |ui| {
            for (name, value) in rows {
                ui.label(title(name, 14.0));
                let color = palette(ui).text_secondary;
                ui.add(egui::Label::new(RichText::new(value).color(color)).selectable(true));
                ui.end_row();
            }
        });
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let copy = FluentButton::new(t("ContextMenu.ServerInformation.CopyInstanceId")).glyph(glyph::COPY);
            if ui.add(copy).clicked() {
                ui.ctx().copy_text(activity.job_id.clone());
            }
        });
    }

    fn game_history(&mut self, ui: &mut Ui) {
        ui.label(title(t("ContextMenu.GameHistory.Title"), 20.0));
        secondary(ui, t("ContextMenu.GameHistory.Description"));

        let count = self.tracker.lock().unwrap().history.len();
        if self.history.as_ref().is_none_or(|(loaded, _)| *loaded != count) {
            let activities = self.tracker.lock().unwrap().merged_history();
            let context = ui.ctx().clone();
            self.history = Some((count, load(ui.ctx(), move || load_history(&context, activities))));
        }
        let Some((_, history)) = &self.history else { return };
        match &*history.lock().unwrap() {
            Loading::Pending => {
                ui.label(t("Common.Loading"));
            }
            Loading::Done(Err(error)) => {
                ui.label(t("Common.NetworkError"));
                secondary(ui, error.as_str());
            }
            Loading::Done(Ok(entries)) => {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    entries.iter().for_each(|entry| show_entry(ui, entry));
                });
            }
        }
    }
}

fn load_history(context: &egui::Context, activities: Vec<Activity>) -> Result<Vec<HistoryEntry>, String> {
    let ids: Vec<u64> = activities.iter().map(|a| a.universe_id).collect();
    let universes = universes(&ids).map_err(|error| {
        logger::error("Ui::LoadHistory", &error);
        format!("{error:#}")
    })?;
    let mut icons: HashMap<u64, Option<TextureHandle>> = HashMap::new();
    for (id, universe) in &universes {
        let icon = universe.icon_url.as_ref().and_then(|url| {
            let mut data = Vec::new();
            std::io::copy(&mut http::download(url).ok()?, &mut data).ok()?;
            super::load_texture(context, url, &data)
        });
        icons.insert(*id, icon);
    }
    Ok(activities
        .into_iter()
        .map(|activity| HistoryEntry {
            universe: universes.get(&activity.universe_id).cloned(),
            icon: icons.get(&activity.universe_id).cloned().flatten(),
            activity,
        })
        .collect())
}

fn show_entry(ui: &mut Ui, entry: &HistoryEntry) {
    let activity = &entry.activity;
    card_frame(ui).show(ui, |ui| {
        ui.horizontal(|ui| {
            if let Some(icon) = &entry.icon {
                ui.image((icon.id(), Vec2::splat(48.0)));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // rejoining a private server would need a code that is not known
                if activity.server_type != ServerType::Private
                    && ui.add(FluentButton::new(t("ContextMenu.GameHistory.Rejoin")).glyph(glyph::PLAY)).clicked()
                {
                    let result = Command::new(PLAYER.executable_path())
                        .arg(activity.invite_link(false))
                        .creation_flags(performance::game_priority())
                        .spawn();
                    if let Err(error) = result {
                        logger::write("Ui::Rejoin", error);
                        win::open(activity.invite_link(false));
                    }
                }
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let (name, creator) = match &entry.universe {
                        Some(universe) => (universe.details.name.as_str(), universe.details.creator.name.as_str()),
                        None => ("?", "?"),
                    };
                    ui.add(egui::Label::new(title(name, 15.0)).truncate());
                    let color = palette(ui).text_tertiary;
                    let text = describe(activity, creator);
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(color)).truncate());
                });
            });
        });
    });
}

fn describe(activity: &Activity, creator: &str) -> String {
    let time = |time: Option<chrono::DateTime<chrono::Local>>| time.map_or(String::new(), |t| t.format("%H:%M").to_string());
    let dash = if locale::current() == "ja" { '~' } else { '-' };
    let mut text = format!("{creator} • {} {dash} {}", time(activity.time_joined), time(activity.time_left));
    if activity.server_type != ServerType::Public {
        text += &format!(" • {}", activity.server_type.name());
    }
    text
}
