//! IPC of portable devices. The only commands that accept `mtp:` locations. Not registered with
//! the AI assistant or automation.

use super::{DeviceDto, Portable, location, transfer};
use crate::copy_engine::{ConflictPolicy, CopyPlan};
use crate::domain::{
    ErrorCode, FsError, OperationId, OperationKind, OperationProgress, OperationState,
};
use crate::ops::{CancelToken, JobBody, OperationQueue};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use tauri::async_runtime::spawn_blocking;
use tauri::{Manager, State};

/// Rows or paths accepted in one call.
const MAX_IDS: usize = 100_000;
/// Listings and plans that can be cancelled at the same time.
const MAX_REQUESTS: usize = 256;

static REQUESTS: LazyLock<Mutex<HashMap<String, CancelToken>>> = LazyLock::new(Mutex::default);

/// A row of a device listing: the `FileEntry` fields plus the opaque id.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified_ms: i64,
    pub hidden: bool,
}

fn invalid(message: &str) -> FsError {
    FsError::new(ErrorCode::InvalidPath, message)
}

fn count(n: usize) -> Result<(), FsError> {
    if n == 0 || n > MAX_IDS {
        return Err(invalid("Nothing selected, or too many items"));
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, FsError> + Send + 'static,
) -> Result<T, FsError> {
    spawn_blocking(job)
        .await
        .map_err(|e| FsError::new(ErrorCode::Io, e.to_string()))?
}

/// A listing for the pane: the rows and what could not be listed.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortableListing {
    pub entries: Vec<PortableEntry>,
    pub skipped: u64,
    pub truncated: bool,
}

/// Run a cancellable read under `request_id` (see [`portable_cancel`]).
async fn cancellable<T: Send + 'static>(
    request_id: Option<String>,
    job: impl FnOnce(&CancelToken) -> Result<T, FsError> + Send + 'static,
) -> Result<T, FsError> {
    let token = CancelToken::default();
    let id = request_id.filter(|id| id.len() <= 64);
    if let (Some(id), Ok(mut map)) = (&id, REQUESTS.lock())
        && map.len() < MAX_REQUESTS
    {
        map.insert(id.clone(), token.clone());
    }
    let result = blocking(move || job(&token)).await;
    if let (Some(id), Ok(mut map)) = (&id, REQUESTS.lock()) {
        map.remove(id);
    }
    result
}

#[tauri::command]
pub fn portable_cancel(request_id: String) {
    if let Ok(map) = REQUESTS.lock()
        && let Some(token) = map.get(&request_id)
    {
        token.cancel();
    }
}

#[tauri::command]
pub async fn portable_devices(
    portable: State<'_, Arc<Portable>>,
) -> Result<Vec<DeviceDto>, FsError> {
    let portable = Arc::clone(&portable);
    blocking(move || Ok(portable.devices()?)).await
}

pub(super) fn list_entries(
    portable: &Portable,
    path: &str,
    cancel: &CancelToken,
) -> Result<PortableListing, FsError> {
    let folder = portable.folder(path, cancel)?;
    let rows = portable.list_folder(&folder.device, &folder.object, cancel)?;
    let entries = rows
        .nodes
        .into_iter()
        .map(|n| PortableEntry {
            path: location::join(path, &n.name),
            hidden: n.name.starts_with('.'),
            is_dir: n.is_dir,
            is_symlink: false,
            // A JavaScript number must be able to hold it.
            size: n.size.unwrap_or(0).min((1 << 53) - 1),
            modified_ms: n.modified_ms,
            id: n.id,
            name: n.name,
        })
        .collect();
    Ok(PortableListing {
        entries,
        skipped: rows.skipped,
        truncated: rows.truncated,
    })
}

#[tauri::command]
pub async fn portable_list(
    path: String,
    request_id: Option<String>,
    portable: State<'_, Arc<Portable>>,
) -> Result<PortableListing, FsError> {
    let portable = Arc::clone(&portable);
    cancellable(request_id, move |cancel| {
        list_entries(&portable, &path, cancel)
    })
    .await
}

/// The disk folder a device copy writes into: exactly the gates of a normal copy target.
pub(super) fn disk_target(target_dir: &str) -> Result<(), FsError> {
    crate::ipc::check_write_target(target_dir)?;
    if !Path::new(target_dir).is_dir() {
        return Err(FsError::new(
            ErrorCode::NotADirectory,
            "The target is not a folder",
        ));
    }
    Ok(())
}

/// Disk sources of a copy to a device: the read gate of a normal copy.
pub(super) fn disk_sources(sources: &[String]) -> Result<Vec<String>, FsError> {
    count(sources.len())?;
    sources
        .iter()
        .map(|s| crate::ipc::prepare_read_source(s))
        .collect()
}

pub(super) fn disk_policy(policy: &str) -> Result<ConflictPolicy, FsError> {
    crate::ipc::parse_policy(policy)
}

/// On a device nothing is ever overwritten.
pub(super) fn device_policy(policy: &str) -> Result<ConflictPolicy, FsError> {
    match crate::ipc::parse_policy(policy)? {
        p @ (ConflictPolicy::Ask | ConflictPolicy::Skip | ConflictPolicy::RenameAuto) => Ok(p),
        _ => Err(invalid(
            "Files on a device cannot be overwritten. Choose Skip or Keep both.",
        )),
    }
}

#[tauri::command]
pub async fn portable_plan_copy_from(
    ids: Vec<String>,
    target_dir: String,
    request_id: Option<String>,
    portable: State<'_, Arc<Portable>>,
) -> Result<CopyPlan, FsError> {
    count(ids.len())?;
    let portable = Arc::clone(&portable);
    cancellable(request_id, move |cancel| {
        disk_target(&target_dir)?;
        // Conflicts and totals do not depend on what the listing lost.
        let walked = transfer::walk(&portable, &ids, false, cancel)?;
        Ok(transfer::plan_from(&walked, Path::new(&target_dir)))
    })
    .await
}

#[tauri::command]
pub async fn portable_plan_copy_to(
    sources: Vec<String>,
    target: String,
    request_id: Option<String>,
    portable: State<'_, Arc<Portable>>,
) -> Result<CopyPlan, FsError> {
    let portable = Arc::clone(&portable);
    cancellable(request_id, move |cancel| {
        let sources = disk_sources(&sources)?;
        let walk = transfer::walk_local(&sources, cancel)?;
        transfer::plan_to(&portable, &walk, &target, cancel)
    })
    .await
}

/// The end of a job, reported the way `enqueue_copy` does.
pub(super) fn finish(
    outcome: transfer::Outcome,
    report: &dyn Fn(OperationProgress),
) -> Result<(), FsError> {
    let cancelled = outcome.cancelled;
    let stop = || FsError::new(ErrorCode::Cancelled, "cancelled");
    let Some(first) = outcome.failures.first() else {
        return if cancelled { Err(stop()) } else { Ok(()) };
    };
    let summary = format!(
        "{} of {} item(s) failed: {}",
        outcome.failures.len(),
        outcome.failures.len() + outcome.copied_files as usize,
        first.message
    );
    report(OperationProgress {
        operation_id: String::new(),
        kind: OperationKind::Copy,
        state: OperationState::Running,
        processed_bytes: outcome.copied_bytes,
        total_bytes: None,
        processed_files: outcome.copied_files,
        total_files: None,
        current_path: None,
        rate_bytes_per_sec: None,
        error: Some(summary.clone()),
        failures: outcome.failures,
        queued_at_ms: None,
        finished_at_ms: None,
    });
    // A cancelled job keeps its notes (what to check on the device).
    if cancelled {
        return Err(stop());
    }
    Err(FsError::new(ErrorCode::Io, summary))
}

fn enqueue(
    queue: &OperationQueue,
    make_body: impl Fn() -> JobBody + Send + Sync + 'static,
) -> OperationId {
    queue.enqueue_retryable(OperationKind::Copy, make_body(), Arc::new(make_body))
}

#[tauri::command]
pub fn portable_enqueue_copy_from(
    ids: Vec<String>,
    target_dir: String,
    policy: String,
    whole_folder: bool,
    portable: State<'_, Arc<Portable>>,
    queue: State<'_, Arc<OperationQueue>>,
) -> Result<OperationId, FsError> {
    count(ids.len())?;
    disk_target(&target_dir)?;
    let policy = disk_policy(&policy)?;
    let portable = Arc::clone(&portable);
    Ok(enqueue(&queue, move || {
        let (portable, ids, target_dir) = (Arc::clone(&portable), ids.clone(), target_dir.clone());
        Box::new(move |cancel, report| {
            // Gated again: the job may run much later.
            disk_target(&target_dir)?;
            let outcome = transfer::copy_from_device(
                &portable,
                &ids,
                whole_folder,
                Path::new(&target_dir),
                policy,
                cancel,
                report,
            );
            finish(outcome, report)
        })
    }))
}

#[tauri::command]
pub fn portable_enqueue_copy_to(
    sources: Vec<String>,
    target: String,
    policy: String,
    portable: State<'_, Arc<Portable>>,
    queue: State<'_, Arc<OperationQueue>>,
) -> Result<OperationId, FsError> {
    let sources = disk_sources(&sources)?;
    let policy = device_policy(&policy)?;
    if location::parse(&target).is_none() {
        return Err(invalid("Not a device folder"));
    }
    let portable = Arc::clone(&portable);
    Ok(enqueue(&queue, move || {
        let (portable, sources, target) = (Arc::clone(&portable), sources.clone(), target.clone());
        Box::new(move |cancel, report| {
            let outcome =
                transfer::copy_to_device(&portable, &sources, &target, policy, cancel, report);
            finish(outcome, report)
        })
    }))
}

/// Copy one file to the session temp folder and open it through the same confirmed shell path as
/// any other file (risky types ask first). Returns whether the OS accepted the launch.
#[tauri::command]
pub async fn portable_open(
    window: tauri::Window,
    id: String,
    request_id: Option<String>,
    app: tauri::AppHandle,
    portable: State<'_, Arc<Portable>>,
) -> Result<bool, FsError> {
    let temp = app
        .try_state::<crate::archive_open::OpenTemp>()
        .map(|t| t.inner().clone())
        .ok_or_else(|| {
            FsError::new(
                ErrorCode::Io,
                "The temporary folder for opened files is not available",
            )
        })?;
    let portable = Arc::clone(&portable);
    let file = cancellable(request_id, move |cancel| {
        transfer::fetch_for_open(&portable, &id, &temp, cancel)
    })
    .await?;
    crate::ipc::open_fetched_file(&window, &file.to_string_lossy()).await
}
