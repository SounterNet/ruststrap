//! The log file. Lines are kept in memory too, for before the file is opened
//! and for the "copy log contents" button.

use std::{
    fmt::Display,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    path::PathBuf,
    sync::Mutex,
};

use chrono::Utc;

use crate::{
    app::PROJECT_NAME,
    frontend::{self, Buttons, Icon},
    locale::tf,
    paths,
};

const MAX_LOGS: usize = 15;

#[derive(Default)]
struct Logger {
    file: Option<File>,
    location: Option<PathBuf>,
    no_write_mode: bool,
    history: Vec<String>,
}

static LOGGER: Mutex<Logger> = Mutex::new(Logger {
    file: None,
    location: None,
    no_write_mode: false,
    history: Vec::new(),
});

fn lock() -> std::sync::MutexGuard<'static, Logger> {
    LOGGER.lock().unwrap_or_else(|e| e.into_inner())
}

/// Replaces the user's folder, so that their name stays out of shared logs.
fn redact(line: &str) -> String {
    let profile = paths::user_profile();
    let profile = profile.to_string_lossy();
    if profile.len() <= 3 {
        return line.to_owned();
    }
    let pattern = format!("(?i){}", regex::escape(&profile));
    match regex::Regex::new(&pattern) {
        Ok(regex) => regex.replace_all(line, "%UserProfile%").into_owned(),
        Err(_) => line.to_owned(),
    }
}

pub fn write(identifier: &str, message: impl Display) {
    let timestamp = Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ");
    let line = redact(&format!("{timestamp} [{identifier}] {message}"));
    if cfg!(debug_assertions) {
        eprintln!("{line}");
    }
    let mut logger = lock();
    if let Some(file) = &mut logger.file {
        let _ = write!(file, "{line}\r\n");
    }
    logger.history.push(line);
}

pub fn error(identifier: &str, error: &anyhow::Error) {
    write(identifier, format_args!("{error:?}"));
}

#[macro_export]
macro_rules! log {
    ($ident:expr, $($arg:tt)*) => {
        $crate::logger::write($ident, format_args!($($arg)*))
    };
}

pub fn contents() -> String {
    lock().history.join("\n")
}

pub fn file_location() -> Option<PathBuf> {
    lock().location.clone()
}

pub fn initialized() -> bool {
    lock().file.is_some()
}

pub fn no_write_mode() -> bool {
    lock().no_write_mode
}

pub fn initialize(use_temp: bool) {
    const IDENT: &str = "Logger::Initialize";

    let directory = if use_temp { paths::temp_logs() } else { paths::logs() };
    let name = format!("{PROJECT_NAME}_{}.log", Utc::now().format("%Y%m%dT%H%M%SZ"));
    let location = directory.join(name);

    log!(IDENT, "Initializing at {}", location.display());

    if initialized() {
        log!(IDENT, "Failed to initialize because logger is already initialized");
        return;
    }

    let file = fs::create_dir_all(&directory)
        .and_then(|_| OpenOptions::new().write(true).create_new(true).open(&location));

    let mut file = match file {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            if no_write_mode() {
                return;
            }
            log!(IDENT, "Failed to initialize because cannot write to {}", directory.display());
            lock().no_write_mode = true;
            frontend::message_box(
                &tf("Logger.NoWriteMode", &[&directory.display()]),
                Icon::Warning,
                Buttons::Ok,
            );
            return;
        }
        Err(e) => {
            log!(IDENT, "Failed to initialize: {e}");
            return;
        }
    };

    {
        let mut logger = lock();
        for line in &logger.history {
            let _ = write!(file, "{line}\r\n");
        }
        logger.file = Some(file);
        logger.location = Some(location);
    }
    log!(IDENT, "Finished initializing!");

    if paths::initialized() {
        delete_old_logs();
    }
}

fn delete_old_logs() {
    let Ok(entries) = fs::read_dir(paths::logs()) else { return };
    let mut logs: Vec<_> = entries
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    logs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in logs.into_iter().skip(MAX_LOGS) {
        log!("Logger::Initialize", "Cleaning up old log file '{}'", path.display());
        if let Err(e) = fs::remove_file(&path) {
            log!("Logger::Initialize", "Failed to delete log! {e}");
        }
    }
}
