//! Downloads, installs, modifies and launches Roblox.
//!
//! All of this runs on one worker thread, while the main thread shows progress.

use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{anyhow, bail, Context, Result};
use base64::{prelude::BASE64_STANDARD, Engine};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::{
    app::{self, ExitCode, PROJECT_NAME, RELEASE_REPOSITORY, VERSION},
    dialog::{DialogHandle, Taskbar},
    frontend::{self, Answer, Buttons, Icon, HELP_URL},
    http,
    launch_settings::{self, LaunchMode},
    locale::{t, tf},
    log, logger, paths, performance, registry,
    roblox::{self, Distribution, Package},
    settings::{md5_file, settings, PerformanceMode, FAST_FLAGS, PLAYER_STATE, SETTINGS, STATE, STUDIO_STATE},
    tray,
    watcher::WatcherData,
    win::{self, NamedMutex, ShellLaunch},
};

const APP_SETTINGS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n\
    <Settings>\r\n\
    \t<ContentFolder>content</ContentFolder>\r\n\
    \t<BaseUrl>http://www.roblox.com</BaseUrl>\r\n\
    </Settings>\r\n";

const WEBVIEW2_CLIENT: &str = r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const CUSTOM_FONT_ASSET: &str = "rbxasset://fonts/CustomFont.ttf";
const CLIENT_SETTINGS: &str = r"ClientSettings\ClientAppSettings.json";
const DOWNLOAD_TRIES: u32 = 5;
/// Background updates need room for two versions at once.
const BACKGROUND_UPDATE_SPACE: u64 = 5_000_000_000;

pub fn kill_event_name() -> String {
    format!("{PROJECT_NAME}-BackgroundUpdaterKillEvent")
}

/// The part that the UI thread needs, for when the user clicks Cancel.
#[derive(Default)]
pub struct CancelToken {
    cancelled: AtomicBool,
    /// The version folder that is being written to.
    installing: Mutex<Option<PathBuf>>,
    roblox_pid: AtomicU32,
    dialog: Mutex<Option<DialogHandle>>,
}

impl CancelToken {
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        const IDENT: &str = "Bootstrapper::Cancel";
        if self.cancelled.swap(true, Ordering::SeqCst) {
            return;
        }
        log!(IDENT, "Cancelling launch...");

        if let Some(directory) = self.installing.lock().unwrap().take() {
            if let Err(e) = fs::remove_dir_all(&directory) {
                log!(IDENT, "Could not fully clean up installation! {e}");
            }
        } else {
            let pid = self.roblox_pid.load(Ordering::Relaxed);
            if pid != 0 {
                let _ = win::kill_process(pid);
            }
        }
        if let Some(dialog) = &*self.dialog.lock().unwrap() {
            dialog.close();
        }
        app::terminate(ExitCode::Cancelled);
    }
}

struct Latest {
    guid: String,
    version: Option<Vec<u32>>,
    directory: PathBuf,
    packages: Vec<Package>,
}

pub struct Bootstrapper {
    mode: LaunchMode,
    distribution: &'static Distribution,
    dialog: Option<DialogHandle>,
    token: Arc<CancelToken>,
    /// Whether this process only exists to update in the background.
    background: bool,

    base_url: String,
    channel: Option<String>,
    latest: Option<Latest>,
    no_connection: bool,
    downloaded: u64,
    download_total: u64,
    fully_extracted: Arc<AtomicBool>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Serialize, Deserialize)]
struct FontFamily {
    name: String,
    faces: Vec<FontFace>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FontFace {
    name: String,
    weight: i32,
    style: String,
    asset_id: String,
}

/// The downloaded file is not what Roblox says it should be.
#[derive(Debug)]
struct ChecksumFailed(String);

impl std::fmt::Display for ChecksumFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ChecksumFailed {}

fn distribution_for(mode: LaunchMode) -> &'static Distribution {
    if matches!(mode, LaunchMode::Studio | LaunchMode::StudioAuth) {
        &roblox::STUDIO
    } else {
        &roblox::PLAYER
    }
}

impl Bootstrapper {
    pub fn new(mode: LaunchMode, dialog: Option<DialogHandle>, background: bool) -> Self {
        let token = Arc::new(CancelToken::default());
        *token.dialog.lock().unwrap() = dialog.clone();
        Self {
            mode,
            distribution: distribution_for(mode),
            dialog,
            token,
            background,
            base_url: String::new(),
            channel: None,
            latest: None,
            no_connection: false,
            downloaded: 0,
            download_total: 0,
            fully_extracted: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn token(&self) -> Arc<CancelToken> {
        self.token.clone()
    }

    fn cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    fn latest(&self) -> Result<&Latest> {
        self.latest.as_ref().context("The latest version is not known")
    }

    fn must_upgrade(&self) -> bool {
        launch_settings::get().force.active
            || STATE.get().force_reinstall
            || !self.distribution.is_installed()
    }

    fn set_status(&self, key: &str) {
        let message = t(key).replace("{product}", self.distribution.product_name);
        log!("Bootstrapper::SetStatus", "{message}");
        if let Some(dialog) = &self.dialog {
            dialog.update(|state| state.message = message);
        }
    }

    fn update_progress(&self) {
        if let Some(dialog) = &self.dialog {
            let progress = self.downloaded as f32 / self.download_total.max(1) as f32;
            dialog.update(|state| state.progress = Some(progress.clamp(0.0, 1.0)));
        }
    }

    fn handle_connection_error(&mut self, error: &anyhow::Error) {
        const IDENT: &str = "Bootstrapper::HandleConnectionError";
        self.no_connection = true;
        log!(IDENT, "Connectivity check failed");
        logger::error(IDENT, error);

        let must_upgrade = self.must_upgrade();
        let mut message = if http::status_code(error).is_some() {
            tf("Dialog.Connectivity.RobloxDown", &[&"[status.roblox.com](https://status.roblox.com)"])
        } else {
            t("Dialog.Connectivity.BadConnection").to_string()
        };
        message += "\n\n";
        message += if must_upgrade {
            t("Dialog.Connectivity.RobloxUpgradeNeeded")
        } else {
            t("Dialog.Connectivity.RobloxUpgradeSkip")
        };
        if must_upgrade {
            message += "\n\n";
            message += t("Dialog.Connectivity.TryAgainLater");
        }
        let icon = if must_upgrade { Icon::Error } else { Icon::Warning };
        frontend::connectivity_dialog(
            &tf("Dialog.Connectivity.UnableToConnect", &[&"Roblox"]),
            &message,
            icon,
            error,
        );
        if must_upgrade {
            app::terminate(ExitCode::Cancelled);
        }
    }

    // ---- the whole process ----

    pub fn run(mut self) -> Result<()> {
        const IDENT: &str = "Bootstrapper::Run";
        log!(IDENT, "Running bootstrapper");

        if let Some(dialog) = &self.dialog {
            dialog.update(|state| state.cancel_enabled = true);
        }
        self.set_status("Bootstrapper.Status.Connecting");

        match roblox::find_base_url() {
            Ok(url) => self.base_url = url,
            Err(error) => self.handle_connection_error(&error),
        }

        let launch = launch_settings::get();
        if settings().check_for_updates && !launch.upgrade.active && self.update_self() {
            return Ok(());
        }

        app::assert_windows_version();

        if self.mode == LaunchMode::Unknown {
            self.fetch_latest_version();
            if self.mode == LaunchMode::Unknown {
                bail!("Failed to deduce launch type");
            }
        }

        // only one instance may touch the installation at a time
        let kind = if self.background { "BackgroundUpdater" } else { "Bootstrapper" };
        let mutex_name = format!("{PROJECT_NAME}-{kind}-{}", self.mode.name());
        let had_to_wait = win::mutex_exists(&mutex_name);
        if had_to_wait {
            if self.background {
                log!(IDENT, "{mutex_name} mutex exists, exiting!");
                return Ok(());
            }
            log!(IDENT, "{mutex_name} mutex exists, waiting...");
            self.set_status("Bootstrapper.Status.WaitingOtherInstances");
        }
        let mut mutex = NamedMutex::new(&mutex_name, None);

        // the other instance has likely changed these
        if had_to_wait {
            SETTINGS.load(true);
            STATE.load(true);
            self.distribution.state.load(true);
        }

        self.fetch_latest_version();
        if self.cancelled() {
            return Ok(());
        }
        // a background update can leave the previous version behind
        if !self.background {
            cleanup_versions();
        }

        let mut all_mods_applied = true;
        if !self.no_connection {
            self.upgrade_if_needed()?;
            if self.cancelled() {
                return Ok(());
            }
            all_mods_applied = self.apply_modifications()?;
        }

        // done on every launch, as the stock bootstrapper likes to change it back
        if self.mode == LaunchMode::Player {
            registry::register_player();
            if !self.background {
                performance::update_gpu_preference(&self.distribution.executable_path());
            }
        } else {
            registry::register_studio();
            mutex.release();
        }

        if !launch.no_launch.active && !self.background && !self.cancelled() {
            if !launch.quiet.active {
                let problem = if !self.fully_extracted.load(Ordering::Relaxed) {
                    Some("ExtractionFailed")
                } else if !all_mods_applied {
                    Some("ModificationsFailed")
                } else {
                    None
                };
                if let Some(name) = problem {
                    tray::balloon(
                        t(&format!("Bootstrapper.{name}.Title")),
                        t(&format!("Bootstrapper.{name}.Message")),
                    );
                }
            }
            self.start_roblox(&mut mutex)?;
        }

        mutex.release();
        if let Some(dialog) = &self.dialog {
            dialog.close();
        }
        Ok(())
    }

    fn upgrade_if_needed(&mut self) -> Result<()> {
        const IDENT: &str = "Bootstrapper::UpgradeIfNeeded";
        let up_to_date = self.distribution.version_guid() == self.latest()?.guid;
        if up_to_date && !self.must_upgrade() {
            return Ok(());
        }

        let updater_mutex = format!("{PROJECT_NAME}-BackgroundUpdater-{}", self.mode.name());
        let mut updater_running = !self.background && win::mutex_exists(&updater_mutex);
        log!(IDENT, "Background updater running: {updater_running}");

        if updater_running && self.must_upgrade() {
            // Roblox cannot start without this, so take over
            if let Ok(event) = win::NamedEvent::new(&kill_event_name()) {
                event.set();
            }
            updater_running = false;
        }
        if updater_running {
            return Ok(());
        }
        if self.can_update_in_background() {
            log!(IDENT, "Starting background updater");
            Command::new(paths::process())
                .args(["-backgroundupdater", self.mode.name()])
                .spawn()
                .context("Could not start the background updater")?;
            return Ok(());
        }
        self.upgrade_roblox()
    }

    // ---- versions and channels ----

    fn channel_key(&self) -> String {
        format!(r"SOFTWARE\ROBLOX Corporation\Environments\{}\Channel", self.distribution.registry_name)
    }

    fn find_channel(&self) -> String {
        const IDENT: &str = "Bootstrapper::FindChannel";
        let launch = launch_settings::get();

        if let Some(channel) = launch.channel.value() {
            log!(IDENT, "Got from channel arg");
            return channel.to_lowercase();
        }
        let link = Regex::new(r"(?i)channel:([a-z0-9_-]+)").unwrap();
        if let Some(found) = link.captures(&launch.roblox_args) {
            log!(IDENT, "Got from launch URI");
            return found[1].to_lowercase();
        }
        if self.mode != LaunchMode::Unknown {
            let saved = registry::read(&self.channel_key(), "www.roblox.com").filter(|c| !c.is_empty());
            if let Some(channel) = saved {
                log!(IDENT, "Got from registry");
                return channel;
            }
        }
        roblox::DEFAULT_CHANNEL.to_string()
    }

    fn save_channel(&self, channel: &str) {
        let is_default = channel.eq_ignore_ascii_case(roblox::DEFAULT_CHANNEL);
        registry::write(&self.channel_key(), "www.roblox.com", if is_default { "" } else { channel });
    }

    fn fetch_latest_version(&mut self) {
        if self.no_connection {
            return;
        }
        if let Err(error) = self.try_fetch_latest_version() {
            self.handle_connection_error(&error);
        }
    }

    fn try_fetch_latest_version(&mut self) -> Result<()> {
        const IDENT: &str = "Bootstrapper::FetchLatestVersion";

        let mut channel = match self.channel.clone() {
            Some(channel) => channel,
            None => self.find_channel(),
        };
        log!(IDENT, "Channel is {channel}");

        let launch = launch_settings::get();
        let (guid, version) = if let Some(guid) = launch.version.value() {
            if !roblox::is_safe_version_guid(guid) {
                bail!("{guid} is not a valid version");
            }
            log!(IDENT, "Version set to {guid} from arguments");
            (guid.to_string(), None)
        } else {
            let binary_type = self.distribution.binary_type;
            let client = match roblox::latest_version(binary_type, &channel)? {
                Some(client) => client,
                None => {
                    log!(IDENT, "Resetting channel from {channel} because it is not available");
                    channel = roblox::DEFAULT_CHANNEL.into();
                    roblox::latest_version(binary_type, &channel)?
                        .context("The default channel is not available")?
                }
            };
            self.save_channel(&channel);
            (client.version_guid, roblox::parse_version(&client.version))
        };
        self.channel = Some(channel.clone());

        if self.latest.as_ref().is_none_or(|latest| latest.guid != guid) {
            let url = roblox::package_url(&self.base_url, &guid, "rbxPkgManifest.txt");
            let packages = roblox::parse_package_manifest(&http::get_text(&url)?)?;
            let directory = paths::versions().join(&guid);
            self.latest = Some(Latest { guid, version, directory, packages });
        }

        if self.mode == LaunchMode::Unknown {
            let packages = &self.latest()?.packages;
            if packages.is_empty() {
                log!(IDENT, "Could not identify launch mode as package manifest is empty");
                return Ok(());
            }
            let is_player = packages.iter().any(|p| p.name == roblox::PLAYER_PACKAGE);
            log!(IDENT, "Identified launch mode from package manifest, is_player: {is_player}");
            self.mode = if is_player { LaunchMode::Player } else { LaunchMode::Studio };
            self.distribution = distribution_for(self.mode);
            self.save_channel(&channel);
        }
        Ok(())
    }

    fn can_update_in_background(&self) -> bool {
        const IDENT: &str = "Bootstrapper::CanUpdateInBackground";
        let no = |reason: &str| {
            log!(IDENT, "Not eligible: {reason}");
            false
        };

        if self.background {
            return no("Is the background updater process");
        }
        if !settings().background_updates_enabled {
            return no("Background updates disabled");
        }
        if self.must_upgrade() {
            return no("Must upgrade is true");
        }
        if win::free_disk_space(&paths::base()).is_none_or(|space| space < BACKGROUND_UPDATE_SPACE) {
            return no("Not enough free space");
        }
        let latest = self.latest.as_ref().and_then(|l| l.version.clone());
        let current = self.distribution.installed_version().and_then(|v| roblox::parse_version(&v));
        let (Some(latest), Some(current)) = (latest, current) else {
            return no("Latest or current version is undefined");
        };
        // the server still accepts clients that are one update behind
        match latest[1].checked_sub(current[1]) {
            Some(0 | 1) => {
                log!(IDENT, "Eligible");
                true
            }
            Some(difference) => no(&format!("Major version diff is {difference}")),
            None => no("Downgrade"),
        }
    }

    // ---- launching ----

    fn start_roblox(&mut self, mutex: &mut NamedMutex) -> Result<()> {
        const IDENT: &str = "Bootstrapper::StartRoblox";
        self.set_status("Bootstrapper.Status.Starting");

        let launch = launch_settings::get();
        let executable = self.distribution.executable_path();
        let directory = self.distribution.directory();

        if self.mode == LaunchMode::StudioAuth {
            Command::new(&executable).raw_arg(&launch.roblox_args).current_dir(&directory).spawn()?;
            return Ok(());
        }

        let logs = paths::roblox().join("logs");
        fs::create_dir_all(&logs)?;
        let old_logs = list_files(&logs);

        // the process handle must not be kept, as Roblox's anticheat objects to that
        let pid = if self.mode == LaunchMode::Player && registry::runs_as_admin(&executable) {
            let launched = win::shell_launch(ShellLaunch {
                file: &executable.to_string_lossy(),
                args: &launch.roblox_args,
                directory: Some(&directory),
                verb: Some("runas"),
                hidden: false,
            });
            match launched {
                Ok(Some(pid)) => Ok(pid),
                Ok(None) => return Ok(()),
                Err(error) => Err(error),
            }
        } else {
            let priority = if self.mode == LaunchMode::Player { performance::game_priority() } else { 0 };
            Command::new(&executable)
                .raw_arg(&launch.roblox_args)
                .current_dir(&directory)
                .creation_flags(priority)
                .spawn()
                .map(|child| child.id())
                .map_err(Into::into)
        };
        let pid = match pid {
            Ok(pid) => pid,
            Err(error) => {
                // makes the next launch reinstall
                let _ = fs::remove_file(&executable);
                return Err(error.context("Could not start Roblox"));
            }
        };
        self.token.roblox_pid.store(pid, Ordering::Relaxed);
        log!(IDENT, "Started Roblox (PID {pid}), waiting for log file");

        let deadline = Instant::now() + Duration::from_secs(15);
        let log_file = loop {
            let new = list_files(&logs)
                .into_iter()
                .find(|file| file.extension().is_some_and(|e| e == "log") && !old_logs.contains(file));
            if new.is_some() || Instant::now() > deadline {
                break new;
            }
            thread::sleep(Duration::from_millis(100));
        };
        let Some(log_file) = log_file else {
            log!(IDENT, "Unable to identify log file");
            frontend::player_error_dialog();
            return Ok(());
        };
        log!(IDENT, "Got log file as {}", log_file.display());

        mutex.release();
        if self.mode != LaunchMode::Player {
            return Ok(());
        }

        let autoclose_pids = start_integrations();

        if settings().enable_activity_tracking || launch.test_mode.active || !autoclose_pids.is_empty() {
            let mut lock = win::interprocess_lock("Watcher", Duration::from_secs(5));
            if lock.acquired() {
                // the watcher takes it over
                lock.release();
                let data = WatcherData {
                    process_id: pid,
                    log_file: Some(log_file),
                    autoclose_pids: Some(autoclose_pids),
                };
                let mut watcher = Command::new(paths::process());
                watcher.arg("-watcher").arg(BASE64_STANDARD.encode(serde_json::to_string(&data)?));
                if launch.test_mode.active {
                    watcher.arg("-testmode");
                }
                watcher.spawn().context("Could not start the watcher")?;
            }
        }

        // the log is created well before the window shows
        thread::sleep(Duration::from_secs(1));
        Ok(())
    }

    // ---- updating Ruststrap itself ----

    /// Returns whether a newer version was started in place of this one.
    fn update_self(&self) -> bool {
        const IDENT: &str = "Bootstrapper::UpdateSelf";
        let Some(repository) = RELEASE_REPOSITORY else { return false };

        if win::processes_named(PROJECT_NAME).len() > 1 {
            log!(IDENT, "More than one instance running, aborting update check");
            return false;
        }
        log!(IDENT, "Checking for updates...");
        let url = format!("https://api.github.com/repos/{repository}/releases/latest");
        let release: Release = match http::get_json(&url) {
            Ok(release) => release,
            Err(error) => {
                logger::error(IDENT, &error);
                return false;
            }
        };
        if roblox::compare_versions(VERSION, &release.tag_name) != Some(std::cmp::Ordering::Less) {
            log!(IDENT, "No updates found");
            return false;
        }

        if let Some(dialog) = &self.dialog {
            dialog.update(|state| state.cancel_enabled = false);
        }
        self.set_status("Bootstrapper.Status.UpgradingBloxstrap");

        match self.start_update(&release) {
            Ok(()) => true,
            Err(error) => {
                logger::error(IDENT, &error);
                let message = tf("Bootstrapper.AutoUpdateFailed", &[&release.tag_name]);
                frontend::message_box(&message, Icon::Information, Buttons::Ok);
                win::open(format!("https://github.com/{repository}/releases/latest"));
                false
            }
        }
    }

    fn start_update(&self, release: &Release) -> Result<()> {
        let asset = release
            .assets
            .iter()
            .find(|a| a.name.to_lowercase().ends_with(".exe") && !a.name.contains(['/', '\\']))
            .context("The release has no executable")?;
        let directory = paths::temp_updates();
        fs::create_dir_all(&directory)?;
        let location = directory.join(format!("{}-{}", release.tag_name.replace(['/', '\\'], "-"), asset.name));

        if !location.exists() {
            // renamed once complete, so that half a file is never run
            let partial = location.with_extension("part");
            io::copy(&mut http::download(&asset.browser_download_url)?, &mut File::create(&partial)?)?;
            fs::rename(&partial, &location)?;
        }

        let launch = launch_settings::get();
        let mut command = Command::new(&location);
        command.arg("-upgrade").args(&launch.args);
        match self.mode {
            LaunchMode::Player if !launch.args.iter().any(|a| a == "-player") => {
                command.arg("-player");
            }
            LaunchMode::Studio if !launch.args.iter().any(|a| a == "-studio") => {
                command.arg("-studio");
            }
            _ => {}
        }
        SETTINGS.save();
        // held until this process has ended, which is when the file can be replaced
        std::mem::forget(win::interprocess_lock("AutoUpdater", Duration::ZERO));
        command.spawn()?;
        Ok(())
    }

    // ---- installing Roblox ----

    fn close_roblox(&self) {
        const IDENT: &str = "Bootstrapper::CloseRoblox";
        if paths::sandbox().is_some() {
            return;
        }
        let name = self.distribution.process_name;
        if self.mode == LaunchMode::Player {
            for pid in win::processes_named(name).into_iter().chain(win::processes_named("RobloxCrashHandler")) {
                if let Err(error) = win::kill_process(pid) {
                    log!(IDENT, "Failed to close process {pid}: {error}");
                }
            }
        } else {
            // Studio may have unsaved work, so let the user handle its prompts
            loop {
                let pids = win::processes_named(name);
                if pids.is_empty() || self.cancelled() {
                    return;
                }
                pids.into_iter().for_each(win::close_main_window);
                thread::sleep(Duration::from_secs(1));
            }
        }
    }

    fn upgrade_roblox(&mut self) -> Result<()> {
        const IDENT: &str = "Bootstrapper::UpgradeRoblox";
        let Latest { guid, directory, packages, .. } = self.latest()?;
        let (guid, directory, packages) = (guid.clone(), directory.clone(), packages.clone());

        fs::create_dir_all(paths::downloads())?;
        fs::create_dir_all(paths::versions())?;
        *self.token.installing.lock().unwrap() = Some(directory.clone());

        if !self.background {
            self.set_status("Bootstrapper.Status.ShuttingDown");
            self.close_roblox();
            if self.cancelled() {
                return Ok(());
            }
            // start clean
            if directory.exists() {
                if let Err(e) = fs::remove_dir_all(&directory) {
                    log!(IDENT, "Failed to delete the latest version directory: {e}");
                }
            }
        }

        let first_install = self.distribution.version_guid().is_empty();
        self.set_status(if first_install {
            "Bootstrapper.Status.Installing"
        } else {
            "Bootstrapper.Status.Upgrading"
        });
        fs::create_dir_all(&directory)?;

        let cached: HashSet<String> = list_files(&paths::downloads())
            .iter()
            .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
            .collect();
        let required: u64 = packages
            .iter()
            .map(|p| p.size + if cached.contains(&p.signature) { 0 } else { p.packed_size })
            .sum();
        if win::free_disk_space(&paths::base()).is_some_and(|free| free < required) {
            frontend::message_box(t("Bootstrapper.NotEnoughSpace"), Icon::Error, Buttons::Ok);
            app::terminate(ExitCode::InstallFailure);
        }

        self.downloaded = 0;
        self.download_total = packages.iter().map(|p| p.packed_size).sum();
        if let Some(dialog) = &self.dialog {
            dialog.update(|state| {
                state.progress = Some(0.0);
                state.taskbar = Taskbar::Normal;
            });
        }

        // packages are extracted in the background while the next ones download
        let extractor = Extractor::start(self.token.clone(), self.fully_extracted.clone());
        for package in &packages {
            self.download_package(&guid, package)?;
            if self.cancelled() {
                return Ok(());
            }
            if package.name != roblox::WEBVIEW2_INSTALLER {
                extractor.add(self.extraction_job(package, &directory, None));
            }
        }

        if let Some(dialog) = &self.dialog {
            dialog.update(|state| {
                state.progress = None;
                state.taskbar = Taskbar::Indeterminate;
            });
        }
        self.set_status("Bootstrapper.Status.Configuring");
        extractor.finish()?;
        if self.cancelled() {
            return Ok(());
        }

        log!(IDENT, "Writing AppSettings.xml...");
        fs::write(directory.join("AppSettings.xml"), APP_SETTINGS)?;

        self.install_webview2(&packages, &directory)?;
        self.migrate_compatibility_flags(&directory);

        self.distribution.state.update(|state| {
            state.version_guid = guid;
            state.package_hashes = packages.iter().map(|p| (p.name.clone(), p.signature.clone())).collect();
            state.size = packages.iter().map(|p| p.size + p.packed_size).sum::<u64>() / 1024;
        });
        if !self.background {
            cleanup_versions();
        }
        delete_unused_packages(&cached);

        let total_size = PLAYER_STATE.get().size + STUDIO_STATE.get().size;
        registry::write(app::UNINSTALL_KEY, "EstimatedSize", u32::try_from(total_size).unwrap_or(u32::MAX));

        STATE.update(|state| state.force_reinstall = false);
        STATE.save();
        self.distribution.state.save();
        self.token.installing.lock().unwrap().take();
        Ok(())
    }

    fn install_webview2(&self, packages: &[Package], directory: &Path) -> Result<()> {
        const IDENT: &str = "Bootstrapper::InstallWebView2";
        let installed = registry::exists_for_machine(&format!(r"SOFTWARE\WOW6432Node\{WEBVIEW2_CLIENT}"))
            || registry::exists(&format!(r"Software\{WEBVIEW2_CLIENT}"));
        if installed || !STATE.get().prompt_webview2_install {
            return Ok(());
        }
        let answer = frontend::message_box_or(
            t("Bootstrapper.WebView2NotFound"),
            Icon::Warning,
            Buttons::YesNo,
            Answer::Yes,
        );
        if answer != Answer::Yes {
            STATE.update(|state| state.prompt_webview2_install = false);
            return Ok(());
        }
        let Some(package) = packages.iter().find(|p| p.name == roblox::WEBVIEW2_INSTALLER) else {
            log!(IDENT, "Aborted runtime install because package does not exist");
            return Ok(());
        };
        self.set_status("Bootstrapper.Status.InstallingWebView2");
        let job = self.extraction_job(package, directory, None);
        job.run(&self.token, &self.fully_extracted)?;
        let Some(target) = job.target else { return Ok(()) };

        Command::new(target.join("MicrosoftEdgeWebview2Setup.exe"))
            .args(["/silent", "/install"])
            .current_dir(&target)
            .status()
            .context("Could not install WebView2")?;
        log!(IDENT, "Finished installing runtime");
        fs::remove_dir_all(&target)?;
        Ok(())
    }

    /// Windows keeps these per path, and the path changes with every version.
    fn migrate_compatibility_flags(&self, new_directory: &Path) {
        let name = self.distribution.executable_name;
        let old = self.distribution.executable_path().display().to_string();
        let new = new_directory.join(name).display().to_string();
        if old == new {
            return;
        }
        if let Some(flags) = registry::read(registry::COMPAT_FLAGS, &old) {
            log!("Bootstrapper::MigrateCompatibilityFlags", "Migrating from {old} to {new}...");
            registry::write(registry::COMPAT_FLAGS, &new, flags);
            registry::delete_value(registry::COMPAT_FLAGS, &old);
        }
    }

    // ---- packages ----

    fn download_package(&mut self, guid: &str, package: &Package) -> Result<()> {
        let ident = format!("Bootstrapper::DownloadPackage.{}", package.name);
        let target = package.download_path();
        fs::create_dir_all(paths::downloads())?;

        let skip = |this: &mut Self| {
            this.downloaded += package.packed_size;
            this.update_progress();
        };
        if target.exists() {
            if md5_file(&target)? == package.signature {
                log!(&ident, "Package is already downloaded, skipping...");
                skip(self);
                return Ok(());
            }
            log!(&ident, "Package is corrupted! Deleting and re-downloading...");
            fs::remove_file(&target)?;
        }

        // the stock bootstrapper may have downloaded it already
        let stock = paths::roblox().join("Downloads").join(&package.signature);
        if md5_file(&stock).is_ok_and(|hash| hash == package.signature) {
            log!(&ident, "Found existing copy at '{}'! Copying to Downloads folder...", stock.display());
            fs::copy(&stock, &target)?;
            skip(self);
            return Ok(());
        }

        let mut url = roblox::package_url(&self.base_url, guid, &package.name);
        for attempt in 1..=DOWNLOAD_TRIES {
            let before = self.downloaded;
            let error = match self.try_download(&url, &target, &package.signature) {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            log!(&ident, "Download failed ({attempt}/{DOWNLOAD_TRIES})");
            logger::error(&ident, &error);
            let _ = fs::remove_file(&target);

            if error.is::<ChecksumFailed>() {
                let page = format!("{HELP_URL}corestrap-cannot-download-roblox/");
                frontend::connectivity_dialog(
                    t("Dialog.Connectivity.UnableToDownload"),
                    &tf("Dialog.Connectivity.UnableToDownloadReason", &[&format!("[{page}]({page})")]),
                    Icon::Error,
                    &error,
                );
                app::terminate(ExitCode::Cancelled);
            }
            if attempt == DOWNLOAD_TRIES {
                return Err(error);
            }
            self.downloaded = before;
            self.update_progress();

            // Some firewalls break HTTPS here. This is not as unsafe as it looks:
            // the file still has to match the hash that came in over HTTPS.
            if error.downcast_ref::<io::Error>().is_some() {
                log!(&ident, "Retrying download over HTTP...");
                url = url.replace("https://", "http://");
            }
        }
        unreachable!()
    }

    fn try_download(&mut self, url: &str, target: &Path, signature: &str) -> Result<()> {
        let mut source = http::download(url)?;
        let mut file = File::create(target)?;
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            if self.cancelled() {
                drop(file);
                let _ = fs::remove_file(target);
                return Ok(());
            }
            let count = source.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            file.write_all(&buffer[..count])?;
            self.downloaded += count as u64;
            self.update_progress();
        }
        drop(file);

        let hash = md5_file(target)?;
        if hash != signature {
            let message =
                format!("Failed to verify download of {url}\n\nExpected hash: {signature}\nGot hash: {hash}");
            return Err(ChecksumFailed(message).into());
        }
        Ok(())
    }

    fn extraction_job(&self, package: &Package, directory: &Path, files: Option<Vec<String>>) -> ExtractionJob {
        ExtractionJob {
            name: package.name.clone(),
            archive: package.download_path(),
            target: self.distribution.package_directory(&package.name).map(|d| directory.join(d)),
            files,
        }
    }

    // ---- mods ----

    /// Returns whether everything worked.
    fn apply_modifications(&mut self) -> Result<bool> {
        const IDENT: &str = "Bootstrapper::ApplyModifications";
        self.set_status("Bootstrapper.Status.ApplyingModifications");
        let Latest { guid, directory, packages, .. } = self.latest()?;
        let (guid, directory, packages) = (guid.clone(), directory.clone(), packages.clone());

        // while the latest version is being installed by the background updater,
        // it is the old one that is about to launch
        let is_latest = self.background || self.distribution.version_guid() == guid;
        let directory = if is_latest { directory } else { self.distribution.directory() };
        let mods = paths::modifications();
        fs::create_dir_all(&mods)?;
        apply_custom_font(&mods, &directory)?;

        let mut success = true;
        let mut applied = Vec::new();
        let use_flags = settings().use_fast_flag_manager;
        let mode = if self.mode == LaunchMode::Player { settings().performance_mode } else { PerformanceMode::Off };
        let changes_flags = use_flags && mode != PerformanceMode::Off;

        for file in walk(&mods) {
            if self.cancelled() {
                return Ok(true);
            }
            let Ok(relative) = file.strip_prefix(&mods) else { continue };
            let relative = relative.to_string_lossy().into_owned();
            let lower = relative.to_lowercase();
            if ((!use_flags || changes_flags) && lower == CLIENT_SETTINGS.to_lowercase())
                || lower.ends_with(".lock")
                || (self.mode == LaunchMode::Player && lower.ends_with(".mesh"))
            {
                continue;
            }

            let target = directory.join(&relative);
            applied.push(relative.clone());
            if target.exists() && md5_file(&file).ok() == md5_file(&target).ok() {
                log!(IDENT, "{relative} already exists in the version folder, and is a match");
                continue;
            }
            match copy_mod(&file, &target) {
                Ok(()) => log!(IDENT, "{relative} has been copied to the version folder"),
                Err(error) => {
                    log!(IDENT, "Failed to apply modification ({relative}): {error}");
                    success = false;
                }
            }
        }

        if changes_flags {
            let flags = serde_json::to_string_pretty(&mode.apply_to(&FAST_FLAGS.get()))?;
            log!(IDENT, "Writing fast flags for performance mode {mode:?}");
            match write_client_settings(&directory.join(CLIENT_SETTINGS), &flags) {
                Ok(()) => applied.push(CLIENT_SETTINGS.to_string()),
                Err(error) => {
                    log!(IDENT, "Failed to write fast flags: {error}");
                    success = false;
                }
            }
        }

        // the rest is about the packages of the latest version, and the updater
        // takes care of that
        if !is_latest {
            return Ok(success);
        }

        // files that used to be modded but no longer are get their original back
        let mut restore: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for file in self.distribution.state.get().mod_manifest {
            if applied.contains(&file) {
                continue;
            }
            match self.distribution.package_of(&file) {
                Some((package, path)) => {
                    log!(IDENT, "{file} was removed as a mod, restoring from {package}");
                    restore.entry(package).or_default().push(path.to_string());
                }
                None => {
                    log!(IDENT, "{file} was removed as a mod but does not belong to a package");
                    if let Some(path) = safe_join(&directory, &file) {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
        for (name, files) in restore {
            let Some(package) = packages.iter().find(|p| p.name == name) else { continue };
            if self.cancelled() {
                return Ok(true);
            }
            self.download_package(&guid, package)?;
            self.extraction_job(package, &directory, Some(files)).run(&self.token, &self.fully_extracted)?;
        }

        // do not undo what a background update has written in the meantime
        let state = self.distribution.state;
        if self.background || !state.changed_on_disk() {
            state.update(|s| s.mod_manifest = applied);
            state.save();
        } else {
            log!(IDENT, "State on disk has changed, not saving mod manifest");
        }
        log!(IDENT, "Finished checking file mods");
        Ok(success)
    }
}

fn write_client_settings(target: &Path, flags: &str) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    win::clear_read_only(target);
    fs::write(target, flags)?;
    Ok(())
}

fn copy_mod(source: &Path, target: &Path) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    win::clear_read_only(target);
    fs::copy(source, target)?;
    win::clear_read_only(target);
    Ok(())
}

/// Instead of replacing fonts, this points every font family at the custom one.
fn apply_custom_font(mods: &Path, version_directory: &Path) -> Result<()> {
    let mod_families = mods.join(r"content\fonts\families");
    if !paths::custom_font().exists() {
        if mod_families.exists() {
            fs::remove_dir_all(&mod_families)?;
        }
        return Ok(());
    }
    fs::create_dir_all(&mod_families)?;
    let families = version_directory.join(r"content\fonts\families");
    fs::create_dir_all(&families)?;

    for file in list_files(&families) {
        let Some(name) = file.file_name() else { continue };
        let target = mod_families.join(name);
        if target.exists() {
            continue;
        }
        log!("Bootstrapper::ApplyCustomFont", "Setting font for {}", name.to_string_lossy());
        let mut family: FontFamily = serde_json::from_slice(&fs::read(&file)?)
            .with_context(|| format!("Could not read font family {}", file.display()))?;
        for face in &mut family.faces {
            face.asset_id = CUSTOM_FONT_ASSET.into();
        }
        fs::write(target, serde_json::to_string_pretty(&family)?)?;
    }
    Ok(())
}

fn list_files(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else { return Vec::new() };
    entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect()
}

fn walk(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// Starts the user's own programs, and returns the ones to close with Roblox.
fn start_integrations() -> Vec<u32> {
    const IDENT: &str = "Bootstrapper::StartIntegrations";
    let mut autoclose = Vec::new();
    for integration in settings().custom_integrations {
        let (name, location) = (&integration.name, &integration.location);
        log!(IDENT, "Launching custom integration '{name}' ({location})");
        let launched = win::shell_launch(ShellLaunch {
            file: location,
            args: &integration.launch_args.replace("\r\n", " ").replace('\n', " "),
            directory: Path::new(location).parent().filter(|p| p.is_dir()),
            verb: None,
            hidden: false,
        });
        match launched {
            Ok(Some(pid)) if pid != 0 && integration.auto_close => autoclose.push(pid),
            Ok(_) => {}
            Err(error) => log!(IDENT, "Failed to launch integration '{name}'! {error:#}"),
        }
    }
    autoclose
}

/// Deletes every version that is not in use.
pub fn cleanup_versions() {
    const IDENT: &str = "Bootstrapper::CleanupVersions";
    let current = [PLAYER_STATE.get().version_guid, STUDIO_STATE.get().version_guid];
    for entry in fs::read_dir(paths::versions()).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !path.is_dir() || current.contains(&name) {
            continue;
        }
        // Windows refuses to delete an executable that is running, so this makes
        // sure that the files of a running Roblox are left alone
        let running = [roblox::PLAYER.executable_name, roblox::STUDIO.executable_name]
            .iter()
            .map(|exe| path.join(exe))
            .any(|exe| exe.exists() && fs::remove_file(exe).is_err());
        if running {
            continue;
        }
        if let Err(e) = fs::remove_dir_all(&path) {
            log!(IDENT, "Failed to delete {}: {e}", path.display());
        }
    }
}

fn delete_unused_packages(cached: &HashSet<String>) {
    if settings().debug_disable_version_package_cleanup {
        return;
    }
    let (player, studio) = (PLAYER_STATE.get().package_hashes, STUDIO_STATE.get().package_hashes);
    let used: HashSet<&String> = player.values().chain(studio.values()).collect();
    for hash in cached.iter().filter(|hash| !used.contains(hash)) {
        log!("Bootstrapper::DeleteUnusedPackages", "Deleting unused package {hash}");
        if let Err(e) = fs::remove_file(paths::downloads().join(hash)) {
            log!("Bootstrapper::DeleteUnusedPackages", "Failed to delete {hash}! {e}");
        }
    }
}

// ---- extraction ----

struct ExtractionJob {
    name: String,
    archive: PathBuf,
    /// `None` if it is not known where the package belongs.
    target: Option<PathBuf>,
    /// Extracts only these, or everything if `None`.
    files: Option<Vec<String>>,
}

impl ExtractionJob {
    fn run(&self, token: &CancelToken, fully_extracted: &AtomicBool) -> Result<()> {
        const IDENT: &str = "Bootstrapper::ExtractPackage";
        let Some(target) = &self.target else {
            log!(IDENT, "WARNING: {} was not found in the package map!", self.name);
            return Ok(());
        };
        log!(IDENT, "Extracting {}...", self.name);
        extract_zip(&self.archive, target, |name, error| {
            // some fonts are known to fail, and Roblox can do without them
            if name.ends_with(".ttf") {
                log!(IDENT, "Failed to extract {name}: {error}");
                fully_extracted.store(false, Ordering::Relaxed);
                Ok(())
            } else {
                Err(error)
            }
        }, |name| {
            !token.is_cancelled()
                && self.files.as_ref().is_none_or(|files| files.iter().any(|f| f.eq_ignore_ascii_case(name)))
        })
        .with_context(|| format!("Could not extract {}", self.name))?;
        log!(IDENT, "Finished extracting {}", self.name);
        Ok(())
    }
}

/// Joins a path from an archive, unless it would end up outside of `root`.
pub fn safe_join(root: &Path, name: &str) -> Option<PathBuf> {
    let mut path = root.to_owned();
    for part in name.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." || part.contains(':') {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

/// Extracts the files for which `wanted` is true. Names use backslashes.
pub fn extract_zip(
    archive: &Path,
    target: &Path,
    on_error: impl Fn(&str, anyhow::Error) -> Result<()>,
    wanted: impl Fn(&str) -> bool,
) -> Result<()> {
    let mut zip = zip::ZipArchive::new(io::BufReader::new(File::open(archive)?))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        // Roblox's packages use backslashes, which is against the standard
        let name = entry.name().replace('/', "\\");
        let name = name.trim_start_matches('\\').to_string();
        let path = safe_join(target, &name).ok_or_else(|| anyhow!("Unsafe path in archive: {name}"))?;
        if name.is_empty() || name.ends_with('\\') {
            if !name.is_empty() && wanted(&name) {
                fs::create_dir_all(&path)?;
            }
            continue;
        }
        if !wanted(&name) {
            continue;
        }
        let mut extract = || -> Result<()> {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            io::copy(&mut entry, &mut File::create(&path)?)?;
            Ok(())
        };
        if let Err(error) = extract() {
            on_error(&name, error)?;
        }
    }
    Ok(())
}

/// Extracts packages on as many threads as there are processors.
struct Extractor {
    jobs: mpsc::Sender<ExtractionJob>,
    workers: Vec<thread::JoinHandle<Result<()>>>,
}

impl Extractor {
    fn start(token: Arc<CancelToken>, fully_extracted: Arc<AtomicBool>) -> Self {
        let (jobs, receiver) = mpsc::channel::<ExtractionJob>();
        let receiver = Arc::new(Mutex::new(receiver));
        let count = thread::available_parallelism().map_or(4, |n| n.get()).min(8);
        let workers = (0..count)
            .map(|_| {
                let (receiver, token, flag) = (receiver.clone(), token.clone(), fully_extracted.clone());
                thread::spawn(move || loop {
                    let job = receiver.lock().unwrap().recv();
                    match job {
                        Ok(job) => job.run(&token, &flag)?,
                        Err(_) => return Ok(()),
                    }
                })
            })
            .collect();
        Self { jobs, workers }
    }

    fn add(&self, job: ExtractionJob) {
        let _ = self.jobs.send(job);
    }

    /// Waits for everything to be extracted.
    fn finish(self) -> Result<()> {
        drop(self.jobs);
        for worker in self.workers {
            worker.join().map_err(|_| anyhow!("An extraction thread has crashed"))??;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn temp_dir(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("ruststrap-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn make_zip(path: &Path, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, text) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn extracts_packages_that_use_backslashes() {
        let directory = temp_dir("backslash");
        let archive = directory.join("a.zip");
        make_zip(&archive, &[(r"sub\one.txt", "1"), ("sub/two.txt", "2"), (r"\root.txt", "3")]);
        let out = directory.join("out");
        extract_zip(&archive, &out, |_, e| Err(e), |_| true).unwrap();
        assert_eq!(fs::read_to_string(out.join(r"sub\one.txt")).unwrap(), "1");
        assert_eq!(fs::read_to_string(out.join(r"sub\two.txt")).unwrap(), "2");
        assert_eq!(fs::read_to_string(out.join("root.txt")).unwrap(), "3");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn extracts_only_wanted_files() {
        let directory = temp_dir("wanted");
        let archive = directory.join("a.zip");
        make_zip(&archive, &[(r"Cursors\a.png", "a"), (r"Cursors\b.png", "b")]);
        let job = ExtractionJob {
            name: "a.zip".into(),
            archive,
            target: Some(directory.join("out")),
            files: Some(vec![r"cursors\A.png".into()]),
        };
        job.run(&CancelToken::default(), &AtomicBool::new(true)).unwrap();
        assert!(directory.join(r"out\Cursors\a.png").exists());
        assert!(!directory.join(r"out\Cursors\b.png").exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn refuses_to_extract_outside_the_folder() {
        let directory = temp_dir("slip");
        let archive = directory.join("a.zip");
        make_zip(&archive, &[(r"..\evil.txt", "x")]);
        assert!(extract_zip(&archive, &directory.join("out"), |_, e| Err(e), |_| true).is_err());
        assert!(!directory.join("evil.txt").exists());
        assert!(safe_join(Path::new("a"), r"C:\x").is_none());
        fs::remove_dir_all(directory).unwrap();
    }

    /// Serves files over HTTP. The first answer for `flaky` is cut off halfway.
    fn serve(files: Vec<(String, Vec<u8>)>, flaky: String) -> String {
        use std::{io::BufRead, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            let mut has_failed = false;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = io::BufReader::new(stream.try_clone().unwrap()).lines();
                let request = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
                let path = request.split(' ').nth(1).unwrap();
                let Some((name, data)) = files.iter().find(|(name, _)| path.ends_with(name)) else {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                };
                let cut = *name == flaky && !std::mem::replace(&mut has_failed, true);
                let sent = if cut { &data[..data.len() / 2] } else { &data[..] };
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len());
                let _ = stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(sent));
            }
        });
        url
    }

    #[test]
    fn installs_and_modifies_roblox() {
        let (_guard, root) = paths::test_sandbox();
        for file in [&PLAYER_STATE.path(), &STATE.path(), &SETTINGS.path()] {
            assert!(!file.exists());
        }

        const CURSOR: &str = r"content\textures\Cursors\arrow.png";
        let family = r#"{"name":"Arial","faces":[{"name":"Regular","weight":400,"style":"normal","assetId":"rbxasset://fonts/arial.ttf"}]}"#;
        let archive = root.join("new.zip");
        let mut files = Vec::new();
        let mut packages = Vec::new();
        for (name, contents) in [
            ("RobloxApp.zip", &[("RobloxPlayerBeta.exe", "game")][..]),
            ("content-fonts.zip", &[(r"families\Arial.json", family), ("arial.ttf", "font")]),
            ("content-textures2.zip", &[(r"Cursors\arrow.png", "original"), (r"other.png", "other")]),
            ("unknown.zip", &[("unknown.txt", "x")]),
        ] {
            make_zip(&archive, contents);
            let data = fs::read(&archive).unwrap();
            packages.push(Package {
                name: name.into(),
                signature: crate::settings::md5_hex(&data),
                packed_size: data.len() as u64,
                size: contents.iter().map(|(_, text)| text.len() as u64).sum(),
            });
            files.push((name.to_string(), data));
        }
        let base_url = serve(files, "content-textures2.zip".into());

        let prepare = |guid: &str| {
            let mut bootstrapper = Bootstrapper::new(LaunchMode::Player, Some(DialogHandle::default()), false);
            bootstrapper.base_url = base_url.clone();
            bootstrapper.latest = Some(Latest {
                guid: guid.into(),
                version: None,
                directory: paths::versions().join(guid),
                packages: packages.clone(),
            });
            bootstrapper
        };

        // a first installation, with mods and a custom font
        let write_mod = |relative: &str, text: &str| {
            let path = paths::modifications().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write_mod(CURSOR, "modded");
        write_mod("extra.dll", "extra");
        write_mod(r"content\fonts\CustomFont.ttf", "custom");
        let mut bootstrapper = prepare("version-1");
        assert!(bootstrapper.must_upgrade());
        bootstrapper.upgrade_if_needed().unwrap();
        assert!(bootstrapper.apply_modifications().unwrap());

        let version = paths::versions().join("version-1");
        let read = |relative: &str| fs::read_to_string(version.join(relative)).unwrap();
        assert!(read("AppSettings.xml").contains("<ContentFolder>content</ContentFolder>"));
        assert_eq!(read("RobloxPlayerBeta.exe"), "game");
        assert_eq!(read(CURSOR), "modded");
        assert_eq!(read("extra.dll"), "extra");
        assert!(read(r"content\fonts\families\Arial.json").contains(CUSTOM_FONT_ASSET));
        assert!(!version.join("unknown.txt").exists());
        assert_eq!(PLAYER_STATE.get().version_guid, "version-1");
        assert!(!bootstrapper.must_upgrade());
        assert_eq!(bootstrapper.downloaded, bootstrapper.download_total, "a retry must not count twice");

        // what is no longer modded goes back to how it was
        SETTINGS.update(|s| s.performance_mode = PerformanceMode::Off);
        fs::remove_dir_all(paths::modifications()).unwrap();
        assert!(prepare("version-1").apply_modifications().unwrap());
        assert_eq!(read(CURSOR), "original");
        assert!(!version.join("extra.dll").exists());
        assert!(read(r"content\fonts\families\Arial.json").contains("arial.ttf"));
        assert!(PLAYER_STATE.get().mod_manifest.is_empty());

        // performance mode adds its flags to the user's, without changing theirs
        let read_flags = || -> crate::settings::FlagMap { serde_json::from_str(&read(CLIENT_SETTINGS)).unwrap() };
        write_mod(CLIENT_SETTINGS, r#"{"FIntDebugForceMSAASamples":"4","FFlagOwn":"True"}"#);
        FAST_FLAGS.load(false);
        SETTINGS.update(|s| s.performance_mode = PerformanceMode::Balanced);
        assert!(prepare("version-1").apply_modifications().unwrap());
        assert_eq!(read_flags().0["FIntDebugForceMSAASamples"], "1");
        assert_eq!(read_flags().0["FFlagOwn"], "True");
        SETTINGS.update(|s| s.performance_mode = PerformanceMode::Off);
        assert!(prepare("version-1").apply_modifications().unwrap());
        assert_eq!(read_flags().0.len(), 2);
        assert_eq!(read_flags().0["FIntDebugForceMSAASamples"], "4");

        // and is of no use when the user does not want any flags to be set
        SETTINGS.update(|s| (s.performance_mode, s.use_fast_flag_manager) = (PerformanceMode::Maximum, false));
        assert!(prepare("version-1").apply_modifications().unwrap());
        assert!(!version.join(CLIENT_SETTINGS).exists());
        SETTINGS.update(|s| s.use_fast_flag_manager = true);

        // an update replaces the old version, using the packages it already has
        let mut bootstrapper = prepare("version-2");
        fs::write(paths::downloads().join("unused"), "x").unwrap();
        bootstrapper.upgrade_if_needed().unwrap();
        assert!(!version.exists());
        assert!(paths::versions().join(r"version-2\RobloxPlayerBeta.exe").exists());
        assert!(!paths::downloads().join("unused").exists());

        // while version 3 is being installed in the background, 2 gets the mods
        write_mod(CURSOR, "modded");
        assert!(prepare("version-3").apply_modifications().unwrap());
        assert_eq!(fs::read_to_string(paths::versions().join("version-2").join(CURSOR)).unwrap(), "modded");
        assert!(!paths::versions().join("version-3").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn starts_roblox_with_the_right_priority() {
        use windows::Win32::System::Threading::{GetPriorityClass, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        let (_guard, root) = paths::test_sandbox();
        PLAYER_STATE.update(|state| state.version_guid = "version-1".into());
        let directory = roblox::PLAYER.directory();
        fs::create_dir_all(&directory).unwrap();
        // stands in for the game, as it can be told how long to run
        fs::copy(paths::system().join("PING.EXE"), roblox::PLAYER.executable_path()).unwrap();
        launch_settings::update(|launch| launch.roblox_args = "-n 6 127.0.0.1".into());
        // otherwise this would start the watcher
        SETTINGS.update(|s| s.enable_activity_tracking = false);

        for (mode, expected) in [(PerformanceMode::Off, 0x20), (PerformanceMode::Balanced, 0x8000)] {
            SETTINGS.update(|s| s.performance_mode = mode);
            let log_file = paths::roblox().join("logs").join(format!("{mode:?}.log"));
            let writer = thread::spawn(move || {
                thread::sleep(Duration::from_millis(500));
                fs::write(log_file, "").unwrap();
            });
            let mut bootstrapper = Bootstrapper::new(LaunchMode::Player, None, false);
            let mut mutex = NamedMutex::new(&format!("ruststrap-test-launch-{}", std::process::id()), None);
            bootstrapper.start_roblox(&mut mutex).unwrap();
            writer.join().unwrap();
            assert!(!mutex.acquired(), "others may launch from here on");

            let pid = bootstrapper.token.roblox_pid.load(Ordering::Relaxed);
            let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.unwrap();
            assert_eq!(unsafe { GetPriorityClass(process) }, expected, "{mode:?}");
            win::kill_process(pid).unwrap();
        }
        launch_settings::update(|launch| launch.roblox_args.clear());
        SETTINGS.update(|s| s.enable_activity_tracking = true);
        thread::sleep(Duration::from_millis(500));
        let _ = fs::remove_dir_all(root);
    }

    /// Uses the real servers. Run with `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs an internet connection"]
    fn downloads_and_extracts_a_real_package() {
        let base_url = roblox::find_base_url().unwrap();
        for distribution in [&roblox::PLAYER, &roblox::STUDIO] {
            let latest = roblox::latest_version(distribution.binary_type, "production").unwrap().unwrap();
            let manifest = http::get_text(&roblox::package_url(&base_url, &latest.version_guid, "rbxPkgManifest.txt"));
            let packages = roblox::parse_package_manifest(&manifest.unwrap()).unwrap();

            for package in &packages {
                assert!(distribution.package_directory(&package.name).is_some(), "{} is not mapped", package.name);
            }

            let package = packages.iter().min_by_key(|p| p.packed_size).unwrap();
            let directory = temp_dir(distribution.binary_type);
            let archive = directory.join(&package.signature);
            let url = roblox::package_url(&base_url, &latest.version_guid, &package.name);
            let mut bootstrapper = Bootstrapper::new(LaunchMode::Player, None, false);
            bootstrapper.try_download(&url, &archive, &package.signature).unwrap();
            assert_eq!(bootstrapper.downloaded, package.packed_size);

            extract_zip(&archive, &directory.join("out"), |_, e| Err(e), |_| true).unwrap();
            let size: u64 = walk(&directory.join("out")).iter().map(|f| f.metadata().unwrap().len()).sum();
            assert_eq!(size, package.size);

            let wrong = bootstrapper.try_download(&url, &archive, "0").unwrap_err();
            assert!(wrong.is::<ChecksumFailed>());
            fs::remove_dir_all(directory).unwrap();
        }
    }
}
