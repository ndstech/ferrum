//! IPC of the Recycle Bin view. The webview sends entry ids, never paths into the bin. Confirming a
//! permanent delete or an Empty happens in the UI before these are called, as for `delete_start`.

use super::system::{SystemShell, system_roots};
use super::{BinRoot, BinShell, DeleteReport, Listing, Policy, RestorePlan, RestoreReport};
use crate::domain::{ErrorCode, FsError};
use tauri::async_runtime::spawn_blocking;

/// Ids accepted in one call.
const MAX_IDS: usize = 100_000;

async fn on_bins<T: Send + 'static>(
    ids: usize,
    job: impl FnOnce(&[BinRoot]) -> T + Send + 'static,
) -> Result<T, FsError> {
    if ids > MAX_IDS {
        return Err(FsError::new(ErrorCode::InvalidPath, "Too many items"));
    }
    spawn_blocking(move || {
        let roots = system_roots().map_err(|e| FsError::new(ErrorCode::Io, e.to_string()))?;
        Ok(job(&roots))
    })
    .await
    .map_err(|e| FsError::new(ErrorCode::Io, e.to_string()))?
}

fn notify(roots: &[BinRoot]) {
    for root in roots.iter().filter(|r| r.dir().is_dir()) {
        SystemShell.changed(root.dir());
    }
}

#[tauri::command]
pub async fn recycle_list() -> Result<Listing, FsError> {
    on_bins(0, super::list).await
}

#[tauri::command]
pub async fn recycle_restore_plan(
    ids: Vec<String>,
    target_dir: Option<String>,
) -> Result<RestorePlan, FsError> {
    on_bins(ids.len(), move |roots| {
        super::plan_restore(roots, &ids, target_dir.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn recycle_restore(
    ids: Vec<String>,
    target_dir: Option<String>,
    policy: Policy,
    conflict_ids: Vec<String>,
) -> Result<RestoreReport, FsError> {
    on_bins(ids.len(), move |roots| {
        let report = super::restore(roots, &ids, target_dir.as_deref(), policy, &conflict_ids);
        notify(roots);
        report
    })
    .await
}

#[tauri::command]
pub async fn recycle_delete(ids: Vec<String>) -> Result<DeleteReport, FsError> {
    on_bins(ids.len(), move |roots| {
        let report = super::delete(roots, &ids);
        notify(roots);
        report
    })
    .await
}

#[tauri::command]
pub async fn recycle_empty() -> Result<(), FsError> {
    spawn_blocking(|| super::empty(&SystemShell))
        .await
        .map_err(|e| FsError::new(ErrorCode::Io, e.to_string()))?
}
