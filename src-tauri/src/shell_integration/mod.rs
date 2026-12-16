//! FER-604: Ferrum as the default file manager (opt in, Settings > Appearance).
//!
//! Three parts, all off until the user turns the setting on:
//! - `registry`: the `Directory`/`Drive` default verb starts `ferrum.exe --open "<folder>"`.
//! - `open_pipe`: that new process hands the folder to the Ferrum already running and exits.
//! - `shellwin`: the running Ferrum registers as a shell window, so "Show in folder"
//!   (`SHOpenFolderAndSelectItems`) selects the file in Ferrum instead of waiting for Explorer.
//!
//! Every request ends in [`deliver`]: it is queued, the frontend is told with [`EVENT`] and pulls
//! the queue with `shell_take_pending_opens`. A request only navigates a pane.
//! Design: `docs/design/fer604-default-file-manager.md`.

pub mod open_pipe;
pub mod registry;
#[cfg(windows)]
mod shellwin;
pub mod target;

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use target::{OpenKind, OpenRequest};

/// Emitted to the main window when a request was queued (no payload: the frontend pulls).
pub const EVENT: &str = "shell://open";
/// At most this many requests wait for the frontend; older ones are dropped.
const MAX_PENDING: usize = 16;
/// The panes report at most this many folders.
const MAX_LIVE: usize = 4;

#[derive(Default)]
pub struct Pending(Mutex<VecDeque<OpenRequest>>);

impl Pending {
    fn push(&self, req: OpenRequest) {
        let mut q = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() >= MAX_PENDING {
            q.pop_front();
        }
        q.push_back(req);
    }
    fn take(&self) -> Vec<OpenRequest> {
        let mut q = self.0.lock().unwrap_or_else(|e| e.into_inner());
        q.drain(..).collect()
    }
}

/// Runs first in `run()`. With `--open <path>` on the command line: when another Ferrum takes the
/// path, this process exits at once; otherwise the (checked) path is returned for this instance.
/// A test profile never forwards (it must not reach the user's real Ferrum).
pub fn early_forward() -> Option<String> {
    let raw = target::open_arg(std::env::args().skip(1))?;
    let path = target::normalize(&raw)?;
    #[cfg(windows)]
    if crate::profile::profile_dir().is_none() && open_pipe::send_to_running(&path) {
        std::process::exit(0);
    }
    Some(path)
}

/// What a checked path is for this instance: a folder to show, a file to reveal, or neither
/// (missing, or not reachable). Touches the file system; never call on the UI thread.
fn classify(path: &str) -> Option<OpenKind> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => Some(OpenKind::Folder),
        Ok(_) => Some(OpenKind::Reveal),
        Err(_) => None,
    }
}

/// A folder Ferrum cannot show goes to Explorer, which reports the problem itself. Explorer is
/// started directly (not through ShellExecute), so our own verb is not invoked again (tested).
fn hand_to_explorer(path: &str) {
    if !fallback_allowed(path, std::time::Instant::now()) {
        log::warn!("explorer fallback for {path} skipped: repeated within {FALLBACK_GAP:?}");
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let explorer = Path::new(&root).join("explorer.exe");
        // `path` passed target::normalize: no quotes or control characters inside.
        if let Err(e) = std::process::Command::new(explorer)
            .raw_arg(format!("\"{path}\""))
            .spawn()
        {
            log::warn!("explorer fallback: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// One Explorer fallback per path in this window. Should a Windows build ever route
/// `explorer.exe <path>` back through our verb, this stops a Ferrum -> Explorer -> Ferrum loop.
const FALLBACK_GAP: std::time::Duration = std::time::Duration::from_secs(10);

fn fallback_allowed(path: &str, now: std::time::Instant) -> bool {
    use std::collections::HashMap;
    static LAST: Mutex<Option<HashMap<String, std::time::Instant>>> = Mutex::new(None);
    let mut guard = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    map.retain(|_, t| now.duration_since(*t) < FALLBACK_GAP);
    let key = target::dir_key(path);
    if map.contains_key(&key) {
        return false;
    }
    map.insert(key, now);
    true
}

fn deliver(app: &tauri::AppHandle, req: OpenRequest) {
    use tauri::{Emitter, Manager};
    if let Some(p) = app.try_state::<Pending>() {
        p.push(req);
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = w.emit(EVENT, ());
    }
}

/// Classifies a path on a worker thread, then delivers it (or hands it to Explorer).
fn deliver_path(app: &tauri::AppHandle, path: String) {
    let app = app.clone();
    std::thread::spawn(move || match classify(&path) {
        Some(kind) => deliver(&app, OpenRequest { path, kind }),
        None => hand_to_explorer(&path),
    });
}

/// Called from `setup`, after the main window exists.
pub fn setup(app: &tauri::AppHandle, startup: Option<String>) {
    use tauri::Manager;
    app.manage(Pending::default());
    if let Some(path) = startup {
        deliver_path(app, path);
    }
    if crate::profile::profile_dir().is_some() {
        return; // a test profile neither serves the pipe nor registers shell windows
    }
    #[cfg(windows)]
    {
        let handle = app.clone();
        open_pipe::serve(move |path| deliver_path(&handle, path));
        let handle = app.clone();
        shellwin::set_sink(Box::new(move |path| {
            // The shell's answer is checked like every other request.
            if let Some(path) = target::normalize(&path.to_string_lossy()) {
                deliver(
                    &handle,
                    OpenRequest {
                        path,
                        kind: OpenKind::Reveal,
                    },
                );
            }
        }));
        if registry::status() == registry::Status::On {
            start_shell_windows(app);
        }
    }
}

#[cfg(windows)]
fn resident_folders() -> Vec<std::path::PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
        FOLDERID_Pictures, FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    };
    let mut out = Vec::new();
    for id in [
        FOLDERID_Downloads,
        FOLDERID_Desktop,
        FOLDERID_Documents,
        FOLDERID_Pictures,
        FOLDERID_Videos,
        FOLDERID_Music,
    ] {
        unsafe {
            if let Ok(p) = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None) {
                if let Ok(s) = p.to_string() {
                    out.push(std::path::PathBuf::from(s));
                }
                CoTaskMemFree(Some(p.0 as *const std::ffi::c_void));
            }
        }
    }
    out
}

#[cfg(windows)]
fn start_shell_windows(app: &tauri::AppHandle) {
    use tauri::Manager;
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    let Ok(hwnd) = w.hwnd() else {
        return;
    };
    let hwnd = hwnd.0 as isize;
    let _ = app.run_on_main_thread(move || {
        shellwin::start(hwnd, resident_folders());
    });
}

#[cfg(windows)]
fn stop_shell_windows(app: &tauri::AppHandle) {
    let _ = app.run_on_main_thread(shellwin::stop);
}

/// Revokes the shell windows on exit (the shell would drop them anyway once calls fail).
pub fn on_exit(app: &tauri::AppHandle) {
    #[cfg(windows)]
    stop_shell_windows(app);
    #[cfg(not(windows))]
    let _ = app;
}

// ── commands ────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn shell_integration_status() -> registry::Status {
    registry::status()
}

/// Turns "Ferrum opens folders" on or off for this user; returns the new status.
#[tauri::command]
pub async fn shell_integration_set(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<registry::Status, String> {
    if crate::profile::profile_dir().is_some() {
        return Err("Tidak tersedia di profil uji".into());
    }
    if enabled {
        if let Err(e) = registry::enable() {
            let _ = registry::disable(); // never leave a half-written handler behind
            return Err(e);
        }
        #[cfg(windows)]
        start_shell_windows(&app);
    } else {
        #[cfg(windows)]
        stop_shell_windows(&app);
        registry::disable()?;
    }
    let _ = &app;
    Ok(registry::status())
}

#[tauri::command]
pub fn shell_take_pending_opens(state: tauri::State<'_, Pending>) -> Vec<OpenRequest> {
    state.take()
}

/// The folders the panes show now, so "Show in folder" finds them. Ignored while off.
#[tauri::command]
pub fn shell_report_pane_folders(app: tauri::AppHandle, folders: Vec<String>) {
    #[cfg(windows)]
    {
        let dirs: Vec<String> = folders
            .iter()
            .take(MAX_LIVE)
            .filter_map(|f| target::normalize(f))
            .collect();
        let _ = app.run_on_main_thread(move || shellwin::set_live(dirs));
    }
    #[cfg(not(windows))]
    let _ = (app, folders);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_queue_is_bounded_and_drains() {
        let p = Pending::default();
        for i in 0..(MAX_PENDING + 3) {
            p.push(OpenRequest {
                path: format!(r"C:\d{i}"),
                kind: OpenKind::Folder,
            });
        }
        let got = p.take();
        assert_eq!(got.len(), MAX_PENDING);
        assert_eq!(got[0].path, r"C:\d3");
        assert!(p.take().is_empty());
    }

    #[test]
    fn explorer_fallback_is_rate_limited_per_path() {
        let t0 = std::time::Instant::now();
        assert!(fallback_allowed(r"Q:\fer604-rate", t0));
        assert!(!fallback_allowed(
            r"q:\FER604-rate\",
            t0 + std::time::Duration::from_secs(1)
        ));
        assert!(fallback_allowed(r"Q:\fer604-other", t0));
        assert!(fallback_allowed(r"Q:\fer604-rate", t0 + FALLBACK_GAP));
    }

    #[test]
    fn classify_sees_folders_and_files() {
        let dir = std::env::temp_dir();
        assert_eq!(classify(&dir.to_string_lossy()), Some(OpenKind::Folder));
        let f = dir.join(format!("fer604-{}.txt", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        assert_eq!(classify(&f.to_string_lossy()), Some(OpenKind::Reveal));
        std::fs::remove_file(&f).unwrap();
        assert_eq!(classify(&f.to_string_lossy()), None);
    }
}
