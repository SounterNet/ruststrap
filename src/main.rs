//! Ruststrap, an alternative Roblox bootstrapper.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod app;
mod bootstrapper;
mod dialog;
mod discord;
mod fast_flags;
mod frontend;
mod game_title;
mod http;
mod installer;
mod launch_handler;
mod launch_settings;
mod locale;
mod logger;
mod mods;
mod paths;
mod performance;
mod registry;
mod roblox;
mod settings;
mod theme_xml;
mod tray;
mod ui;
mod watcher;
mod win;

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        log!("App::PanicHook", "{info}\n{backtrace}");
    }));
    if std::panic::catch_unwind(app::run).is_err() {
        frontend::fatal(&anyhow::anyhow!("Ruststrap has crashed. The log file has more information."));
    }
}
