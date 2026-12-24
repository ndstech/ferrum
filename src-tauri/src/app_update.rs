//! FER-609: signed in-app update (design: `docs/design/fer609-auto-update.md`).
//!
//! `tauri-plugin-updater` is used from Rust only: the webview has none of its permissions and
//! reaches it through three commands that take no URL, version, path or key.
//!
//! - The public key is `plugins.updater.pubkey` in `tauri.conf.json`. While it is empty there is
//!   no channel: the plugin is not registered, nothing is requested and the UI hides the feature.
//! - The endpoint is [`ENDPOINT`], HTTPS only, redirects and download included.
//! - An installer is run only after its signature verifies, and the signature must name the
//!   announced version (`requireSignedVersion`), so an old signed build cannot be offered as new.
//! - `install` acts only on the update the backend itself found last, and only while no file job
//!   runs (`busy`, the operation queue, manual sync leases, other Ferrum processes).

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, Url};
use tauri_plugin_updater::{Error as UpdaterError, Update, UpdaterExt};

use crate::domain::{ErrorCode, FsError, OperationKind, OperationProgress, OperationState};

/// The only place updates are looked for. GitHub's `latest` skips drafts and pre-releases.
pub const ENDPOINT: &str = "https://github.com/ndstech/ferrum/releases/latest/download/latest.json";

/// Event to the main window: the daily check found a newer version.
const AVAILABLE_EVENT: &str = "app-update://available";
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const CHECK_EVERY_SECS: u64 = 24 * 60 * 60;
const STARTUP_DELAY: Duration = Duration::from_secs(20);
const LOOP_STEP: Duration = Duration::from_secs(60 * 60);
const STAMP_FILE: &str = "update-check";
const MAX_NOTES_CHARS: usize = 20_000;

/// Where updates come from and which key signs them.
#[derive(Debug, Clone)]
pub struct Channel {
    pubkey: String,
    endpoint: Url,
    /// False only in tests, which serve a local plain-HTTP endpoint.
    https_only: bool,
}

impl Channel {
    /// The channel of this build, from `plugins.updater` of the configuration. `None` (feature
    /// off) without a public key, and also when the configuration weakens a check.
    pub fn production(config: Option<&serde_json::Value>) -> Option<Self> {
        let config = config?.as_object()?;
        let pubkey = config.get("pubkey")?.as_str()?.trim();
        let flag = |name: &str| config.get(name).and_then(|v| v.as_bool()) == Some(true);
        let weakened = !flag("requireSignedVersion")
            || flag("allowDowngrades")
            || config.keys().any(|k| k.starts_with("dangerous"));
        if pubkey.is_empty() || weakened {
            return None;
        }
        Some(Self {
            pubkey: pubkey.to_owned(),
            endpoint: Url::parse(ENDPOINT).ok()?,
            https_only: true,
        })
    }

    #[cfg(test)]
    fn local(pubkey: &str, endpoint: &str, https_only: bool) -> Self {
        Self {
            pubkey: pubkey.to_owned(),
            endpoint: Url::parse(endpoint).expect("test endpoint"),
            https_only,
        }
    }
}

/// What the UI is told about a newer version. `notes` is untrusted text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub version: String,
    pub notes: String,
}

impl Offer {
    fn of(update: &Update) -> Self {
        Self {
            version: update.version.clone(),
            notes: update
                .body
                .as_deref()
                .unwrap_or_default()
                .chars()
                .take(MAX_NOTES_CHARS)
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    /// False = no update key in this build: the UI hides the feature.
    pub available: bool,
    pub current_version: String,
    pub offer: Option<Offer>,
}

pub struct UpdateState {
    channel: Option<Channel>,
    found: Mutex<Option<Update>>,
    installing: AtomicBool,
}

impl UpdateState {
    pub fn new(channel: Option<Channel>) -> Self {
        Self {
            channel,
            found: Mutex::new(None),
            installing: AtomicBool::new(false),
        }
    }

    fn found(&self) -> Option<Update> {
        self.found.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn set_found(&self, update: Option<Update>) {
        *self.found.lock().unwrap_or_else(|p| p.into_inner()) = update;
    }
}

fn not_available() -> FsError {
    FsError::new(
        ErrorCode::Unsupported,
        "Updates are not available in this build",
    )
}

fn check_failed(e: UpdaterError) -> FsError {
    log::debug!("update check failed: {e}");
    FsError::new(ErrorCode::Io, "Could not check for updates")
}

/// Looks for a newer version and remembers it for [`install_in`].
pub async fn check_in<R: Runtime>(
    app: &AppHandle<R>,
    state: &UpdateState,
) -> Result<Option<Offer>, FsError> {
    let channel = state.channel.as_ref().ok_or_else(not_available)?;
    let https_only = channel.https_only;
    let builder = app
        .updater_builder()
        .pubkey(channel.pubkey.clone())
        .endpoints(vec![channel.endpoint.clone()])
        .map_err(check_failed)?
        .timeout(CHECK_TIMEOUT)
        // Applies to the check and the download, redirects included.
        .configure_client(move |client| client.https_only(https_only))
        // Restart after the install, without handing this process's arguments (a folder name
        // from the shell) to the elevated installer.
        .restart_after_install(false)
        .installer_arg("/R")
        // The installer ends the process without the normal exit event.
        .on_before_exit(crate::window_state::save_now);
    #[cfg(test)]
    let builder = builder.no_proxy();
    let update = builder
        .build()
        .map_err(check_failed)?
        .check()
        .await
        .map_err(check_failed)?;
    let offer = update.as_ref().map(Offer::of);
    state.set_found(update);
    Ok(offer)
}

struct Installing<'a>(&'a AtomicBool);

impl Drop for Installing<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn busy_error(jobs: &[&str]) -> FsError {
    FsError::new(
        ErrorCode::Busy,
        format!(
            "The update was not installed because this is still running: {}. \
             Try again when it has finished.",
            jobs.join(", ")
        ),
    )
}

fn download_failed(e: UpdaterError) -> FsError {
    log::warn!("update download failed: {e}");
    let unverified = matches!(
        e,
        UpdaterError::Minisign(_)
            | UpdaterError::Base64(_)
            | UpdaterError::SignatureUtf8(_)
            | UpdaterError::MissingSignedVersion
            | UpdaterError::SignedVersionMismatch { .. }
    );
    FsError::new(
        ErrorCode::Io,
        if unverified {
            "The update could not be verified and was not installed"
        } else {
            "The update could not be downloaded"
        },
    )
}

/// Downloads the update found by [`check_in`], verifies it and hands it to `launch`.
///
/// `hold` answers "may an installer start now?": `Err` names what runs, `Ok` returns a value that
/// keeps new jobs from starting for as long as it lives. It is asked before the download and
/// again, for the launch itself, after it.
pub async fn install_in<H: Send + 'static>(
    state: &UpdateState,
    hold: impl Fn() -> Result<H, Vec<&'static str>>,
    launch: impl FnOnce(&Update, &[u8]) -> Result<(), String> + Send + 'static,
) -> Result<(), FsError> {
    if state.channel.is_none() {
        return Err(not_available());
    }
    if state.installing.swap(true, Ordering::SeqCst) {
        return Err(FsError::new(
            ErrorCode::Busy,
            "The update is already being installed",
        ));
    }
    let _installing = Installing(&state.installing);
    let mut update = state
        .found()
        .ok_or_else(|| FsError::new(ErrorCode::NotFound, "Check for updates first"))?;
    drop(hold().map_err(|jobs| busy_error(&jobs))?);
    update.timeout = Some(DOWNLOAD_TIMEOUT);
    // Returns bytes only when the signature and the signed version check out.
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(download_failed)?;
    let held = hold().map_err(|jobs| busy_error(&jobs))?;
    tauri::async_runtime::spawn_blocking(move || {
        let _held = held;
        launch(&update, &bytes)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|result| result)
    .map_err(|e| {
        log::warn!("update installer not started: {e}");
        FsError::new(ErrorCode::Io, "The installer was not started")
    })
}

/// Names what must finish before an installer may stop Ferrum.
fn busy_labels(
    jobs: &[crate::busy::Job],
    queue: &[OperationProgress],
    manual_syncs: usize,
    other_process: bool,
) -> Vec<&'static str> {
    use crate::busy::Job;
    let mut labels: Vec<&'static str> = queue
        .iter()
        .filter(|op| {
            matches!(
                op.state,
                OperationState::Queued | OperationState::Running | OperationState::Paused
            )
        })
        .map(|op| match op.kind {
            OperationKind::Copy => "copy",
            OperationKind::Move => "move",
            OperationKind::Delete => "delete",
            OperationKind::Create | OperationKind::Rename => "file operation",
        })
        .collect();
    let queued = !labels.is_empty();
    for job in jobs {
        match job {
            Job::Queue if queued => {}
            Job::Queue => labels.push("file operation"),
            Job::Delete => labels.push("delete"),
            Job::Archive => labels.push("archive"),
            Job::Sync => labels.push("sync"),
            Job::RecycleBin => labels.push("Recycle Bin"),
        }
    }
    if manual_syncs > 0 {
        labels.push("sync");
    }
    if other_process {
        labels.push("another Ferrum process (close it first)");
    }
    let mut seen = Vec::new();
    labels.retain(|label| {
        let new = !seen.contains(label);
        seen.push(*label);
        new
    });
    labels
}

/// The production `hold` of [`install_in`].
fn app_hold<R: Runtime>(
    app: &AppHandle<R>,
) -> Result<crate::busy::Freeze<'static>, Vec<&'static str>> {
    // Frozen first, so nothing can start between the looks below and the launch.
    let freeze = crate::busy::global().freeze();
    let queue = app
        .try_state::<std::sync::Arc<crate::ops::OperationQueue>>()
        .map(|q| q.snapshot())
        .unwrap_or_default();
    let manual_syncs = app
        .try_state::<crate::automation::commands::AutomationState>()
        .map_or(0, |s| s.leases.held_count());
    let jobs = freeze.as_ref().err().cloned().unwrap_or_default();
    let labels = busy_labels(&jobs, &queue, manual_syncs, other_process_running());
    match freeze {
        Ok(freeze) if labels.is_empty() => Ok(freeze),
        Err(_) if labels.is_empty() => Err(vec!["another update install"]),
        _ => Err(labels),
    }
}

/// The NSIS installer closes every running copy of Ferrum, so a second process (whose jobs this
/// one cannot see) must be closed by the user first.
#[cfg(windows)]
fn other_process_running() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let Some(own) = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
    else {
        return false;
    };
    // SAFETY: the snapshot handle is checked and closed; `entry` is a plain struct whose size
    // field is set as the API requires.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 && !found {
            let len = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
            found = entry.th32ProcessID != std::process::id() && name == own;
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        found
    }
}

#[cfg(not(windows))]
fn other_process_running() -> bool {
    false
}

/// Whether the daily check runs now. `last` is the time of the last attempt (Unix seconds).
fn auto_check_due(enabled: bool, last: Option<u64>, now: u64) -> bool {
    enabled && last.is_none_or(|last| last > now || now - last >= CHECK_EVERY_SECS)
}

fn read_stamp(dir: &Path) -> Option<u64> {
    std::fs::read_to_string(dir.join(STAMP_FILE))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn write_stamp(dir: &Path, now: u64) {
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(dir.join(STAMP_FILE), now.to_string()));
    if let Err(e) = written {
        log::debug!("update check time not saved: {e}");
    }
}

/// The daily check: quiet on every failure (offline, no release yet).
fn daily_check_loop<R: Runtime>(app: AppHandle<R>) {
    std::thread::sleep(STARTUP_DELAY);
    let mut last = None;
    loop {
        let enabled = crate::profile::config_dir(&app)
            .is_some_and(|dir| crate::prefs::load_from(&dir).check_for_updates);
        let data = crate::profile::data_dir(&app);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        last = data.as_deref().and_then(read_stamp).or(last);
        if auto_check_due(enabled, last, now) {
            last = Some(now);
            if let Some(dir) = data.as_deref() {
                write_stamp(dir, now);
            }
            let state = app.state::<UpdateState>();
            if let Ok(Some(offer)) = tauri::async_runtime::block_on(check_in(&app, &state)) {
                let _ = app.emit_to("main", AVAILABLE_EVENT, offer);
            }
        }
        std::thread::sleep(LOOP_STEP);
    }
}

/// Called once from the app setup.
pub fn setup<R: Runtime>(app: &AppHandle<R>) {
    let mut channel = Channel::production(app.config().plugins.0.get("updater"));
    if channel.is_some()
        && let Err(e) = app.plugin(tauri_plugin_updater::Builder::new().build())
    {
        log::warn!("updater unavailable: {e}");
        channel = None;
    }
    let enabled = channel.is_some();
    app.manage(UpdateState::new(channel));
    // A test profile never looks for updates on its own.
    if enabled && crate::profile::profile_dir().is_none() {
        let app = app.clone();
        std::thread::spawn(move || daily_check_loop(app));
    }
}

fn require_main<R: Runtime>(webview: &tauri::Webview<R>) -> Result<(), FsError> {
    if webview.label() == "main" {
        Ok(())
    } else {
        Err(not_available())
    }
}

#[tauri::command]
pub fn app_update_status<R: Runtime>(
    app: AppHandle<R>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, UpdateState>,
) -> UpdateStatus {
    let available = state.channel.is_some() && require_main(&webview).is_ok();
    UpdateStatus {
        available,
        current_version: app.package_info().version.to_string(),
        offer: available
            .then(|| state.found())
            .flatten()
            .as_ref()
            .map(Offer::of),
    }
}

#[tauri::command]
pub async fn app_update_check<R: Runtime>(
    app: AppHandle<R>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, UpdateState>,
) -> Result<Option<Offer>, FsError> {
    require_main(&webview)?;
    check_in(&app, &state).await
}

#[tauri::command]
pub async fn app_update_install<R: Runtime>(
    app: AppHandle<R>,
    webview: tauri::Webview<R>,
    state: tauri::State<'_, UpdateState>,
) -> Result<(), FsError> {
    require_main(&webview)?;
    let held_app = app.clone();
    install_in(
        &state,
        move || app_hold(&held_app),
        // On success this starts the installer (Windows asks for elevation) and exits.
        |update, bytes| update.install(bytes).map_err(|e| e.to_string()),
    )
    .await
}

#[cfg(test)]
#[path = "app_update_tests.rs"]
mod tests;
