//! Restoring entries: to where they were, or into a chosen folder.
//!
//! Same volume: a rename that never replaces (`MoveFileExW` without `REPLACE_EXISTING`). Another
//! volume: the move engine moves `$R` into a new staging folder on the target volume, from where the
//! same no-replace rename gives it its original name.

use super::{BinRoot, Entry, ItemFailure, resolve_ids, split_original};
use crate::copy_engine::ConflictPolicy;
use crate::domain::{ErrorCode, FsError};
use crate::ops::CancelToken;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MAX_NUMBERED: u32 = 10_000;

/// What to do with a conflict the user was shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Policy {
    Skip,
    Overwrite,
    Rename,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreConflict {
    pub id: String,
    pub destination: String,
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePlan {
    pub conflicts: Vec<RestoreConflict>,
    /// Entries that cannot be restored there, with the reason.
    pub blocked: Vec<ItemFailure>,
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub restored: usize,
    /// Restored under another name (Auto-Rename).
    pub renamed: usize,
    pub skipped: usize,
    pub failed: Vec<ItemFailure>,
}

fn invalid(message: &str) -> FsError {
    FsError::new(ErrorCode::InvalidPath, message)
}

fn drive_letter(path: &str) -> Option<char> {
    let plain = crate::path_guard::strip_verbatim(path);
    let mut chars = plain.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':')).then(|| letter.to_ascii_uppercase())
}

/// A single name that Windows will create exactly as written.
fn check_component(name: &str) -> Result<(), FsError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
        || crate::path_guard::is_reserved_device_name(name)
    {
        return Err(invalid("The stored name is not a safe Windows name"));
    }
    Ok(())
}

/// The original path in `$I` is untrusted: an absolute drive path on the volume of its bin, made of
/// safe components only (no `..`, device, UNC or stream spelling).
pub fn check_original_path(original: &str, volume: &Path) -> Result<PathBuf, FsError> {
    let normalised = crate::path_guard::check_str(original)?;
    let letter = drive_letter(&normalised);
    if normalised.starts_with(r"\\") || letter.is_none() {
        return Err(invalid("The original location is not a local drive path"));
    }
    if letter != drive_letter(&volume.to_string_lossy()) {
        return Err(invalid(
            "The original location is on another drive than its Recycle Bin",
        ));
    }
    for component in normalised[3..].split('\\') {
        check_component(component)?;
    }
    if crate::recycle_gate::in_system_area(&normalised) {
        return Err(invalid("The original location is a system folder"));
    }
    Ok(PathBuf::from(normalised))
}

/// A chosen target folder: the same gates as the target of a copy or move.
fn check_target_dir(dir: &str) -> Result<PathBuf, FsError> {
    let normalised = crate::path_guard::check_str(dir)?;
    if crate::path_guard::has_reserved_device_component(&normalised)
        || crate::path_guard::is_local_machine_unc(&normalised)
        || crate::recycle_gate::in_system_area(&normalised)
    {
        return Err(invalid("This folder cannot be a restore target"));
    }
    let path = PathBuf::from(&normalised);
    if !path.is_dir() {
        return Err(FsError::new(
            ErrorCode::NotADirectory,
            "Target is not a folder",
        ));
    }
    Ok(path)
}

/// Where `entry` goes. Nothing is created or changed.
fn destination(
    roots: &[BinRoot],
    entry: &Entry,
    target_dir: Option<&str>,
) -> Result<PathBuf, FsError> {
    let dest = match target_dir {
        Some(dir) => {
            let name = split_original(&entry.record.original_path).1;
            check_component(name)?;
            check_target_dir(dir)?.join(name)
        }
        None => {
            let root = roots
                .iter()
                .find(|r| entry.content_path.parent() == Some(r.dir()))
                .ok_or_else(|| invalid("Unknown Recycle Bin"))?;
            let dest = check_original_path(&entry.record.original_path, &root.volume)?;
            check_redirect(&dest)?;
            dest
        }
    };
    let text = dest.to_string_lossy();
    // A folder may not become a Startup folder or one of its ancestors either.
    if entry.is_dir {
        crate::startup_guard::check_rename_to(&text)?;
    } else {
        crate::startup_guard::check_into(&text)?;
    }
    crate::protected_dirs::check_write_target(&text)?;
    Ok(dest)
}

/// A junction put in the way since the deletion must not carry the restore to another drive or into
/// a system folder: the deepest existing ancestor is resolved and checked.
fn check_redirect(dest: &Path) -> Result<(), FsError> {
    for ancestor in dest.ancestors().skip(1) {
        if std::fs::symlink_metadata(ancestor).is_err() {
            continue;
        }
        let real = std::fs::canonicalize(ancestor)
            .map_err(|_| invalid("The original location cannot be checked"))?;
        let real = crate::path_guard::strip_verbatim(&real.to_string_lossy());
        if drive_letter(&real) != drive_letter(&dest.to_string_lossy())
            || crate::recycle_gate::in_system_area(&real)
            || !ancestor.is_dir()
        {
            return Err(invalid("The original location now leads somewhere else"));
        }
        return Ok(());
    }
    Err(invalid("The drive of the original location is not there"))
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn failure(id: String, name: &str, message: impl Into<String>) -> ItemFailure {
    ItemFailure {
        id,
        name: name.to_string(),
        message: message.into(),
    }
}

/// Which entries would collide (with a file on disk or with an earlier entry of the same batch) and
/// which cannot be restored at all. Changes nothing.
pub fn plan_restore(roots: &[BinRoot], ids: &[String], target_dir: Option<&str>) -> RestorePlan {
    let mut plan = RestorePlan::default();
    let mut claimed = HashSet::new();
    for (id, found) in resolve_ids(roots, ids) {
        let entry = match found {
            Ok(entry) => entry,
            Err(message) => {
                plan.blocked.push(failure(id, "", message));
                continue;
            }
        };
        match destination(roots, &entry, target_dir) {
            Ok(dest) => {
                let again = !claimed.insert(crate::path_guard::path_key(&dest));
                if again || exists(&dest) {
                    plan.conflicts.push(RestoreConflict {
                        id,
                        destination: dest.to_string_lossy().into_owned(),
                    });
                }
            }
            Err(e) => plan.blocked.push(failure(id, entry.name(), e.message)),
        }
    }
    plan
}

enum Placed {
    /// Moved to this path.
    At(PathBuf),
    Skipped,
    /// A rename cannot reach the destination (nothing was changed).
    OtherVolume,
}

/// `ERROR_NOT_SAME_DEVICE`.
const NOT_SAME_DEVICE: i32 = 17;

/// Restore entries. `policy` applies only to the ids in `conflict_ids` (the conflicts the user saw);
/// any other collision is skipped, so nothing is ever replaced silently.
pub fn restore(
    roots: &[BinRoot],
    ids: &[String],
    target_dir: Option<&str>,
    policy: Policy,
    conflict_ids: &[String],
) -> RestoreReport {
    let _busy = crate::busy::enter(crate::busy::Job::RecycleBin); // FER-609
    restore_with(roots, ids, target_dir, policy, conflict_ids, false)
}

/// `force_cross_volume` keeps the other-volume path testable on one drive (as `run_move` does).
pub(crate) fn restore_with(
    roots: &[BinRoot],
    ids: &[String],
    target_dir: Option<&str>,
    policy: Policy,
    conflict_ids: &[String],
    force_cross_volume: bool,
) -> RestoreReport {
    let mut report = RestoreReport::default();
    // Destinations this batch already filled: Overwrite must not replace one restored item by another.
    let mut written = HashSet::new();
    let mut items = Vec::new();
    for (id, found) in resolve_ids(roots, ids) {
        let entry = match found {
            Ok(entry) => entry,
            Err(message) => {
                report.failed.push(failure(id, "", message));
                continue;
            }
        };
        match destination(roots, &entry, target_dir) {
            Ok(dest) => items.push((id, entry, dest)),
            Err(e) => report.failed.push(failure(id, entry.name(), e.message)),
        }
    }
    // Folders before what lies inside them: a parent recreated for a child would block the folder.
    items.sort_by_key(|(_, _, dest)| dest.components().count());
    for (id, entry, dest) in items {
        let mut chosen = if conflict_ids.contains(&id) {
            policy
        } else {
            Policy::Skip
        };
        let key = crate::path_guard::path_key(&dest);
        if chosen == Policy::Overwrite && written.contains(&key) {
            chosen = Policy::Rename;
        }
        let other_volume = force_cross_volume
            || drive_letter(&dest.to_string_lossy())
                != drive_letter(&entry.content_path.to_string_lossy());
        let outcome = prepare_parent(&dest).and_then(|()| {
            if other_volume {
                return place_across(&entry, &dest, chosen, force_cross_volume);
            }
            match place(&entry.content_path, &dest, chosen)? {
                // The chosen folder is on another volume behind a mount point or junction.
                Placed::OtherVolume if target_dir.is_some() => {
                    place_across(&entry, &dest, chosen, force_cross_volume)
                }
                placed => Ok(placed),
            }
        });
        match outcome {
            Ok(Placed::OtherVolume) => report.failed.push(failure(
                id,
                entry.name(),
                "The original location is now on another drive; use Restore to folder",
            )),
            Ok(Placed::Skipped) => report.skipped += 1,
            Ok(Placed::At(path)) => {
                // Only now that `$R` is gone. A record left behind is invisible (no `$R`).
                if let Err(e) = std::fs::remove_file(&entry.info_path) {
                    log::warn!("restored, but the Recycle Bin record stayed behind: {e}");
                }
                if crate::path_guard::path_key(&path) != key {
                    report.renamed += 1;
                }
                written.insert(crate::path_guard::path_key(&path));
                report.restored += 1;
            }
            Err(message) => report.failed.push(failure(id, entry.name(), message)),
        }
    }
    report
}

/// Recreate a missing parent folder.
fn prepare_parent(dest: &Path) -> Result<(), String> {
    match dest.parent() {
        Some(parent) => std::fs::create_dir_all(parent)
            .map_err(|e| format!("The folder could not be created: {e}")),
        None => Err("No parent folder".to_string()),
    }
}

fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let verbatim = |p: &Path| {
        let text = p.to_string_lossy();
        if text.starts_with(r"\\?\") {
            p.to_path_buf()
        } else {
            PathBuf::from(crate::path_guard::verbatim_path(&text))
        }
    };
    crate::copy_native::rename_no_replace(&verbatim(from), &verbatim(to))
}

/// `name (n).ext` for a file, `name (n)` for a folder.
fn numbered(dest: &Path, is_dir: bool, n: u32) -> PathBuf {
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    let (stem, ext) = match name.rfind('.') {
        Some(at) if at > 0 && !is_dir => name.split_at(at),
        _ => (name.as_ref(), ""),
    };
    dest.with_file_name(format!("{stem} ({n}){ext}"))
}

/// Move `from` (same volume) to `dest`; a collision is handled by `policy`.
fn place(from: &Path, dest: &Path, policy: Policy) -> Result<Placed, String> {
    let error = match rename_new(from, dest) {
        Ok(()) => return Ok(Placed::At(dest.to_path_buf())),
        Err(e) => e,
    };
    if error.raw_os_error() == Some(NOT_SAME_DEVICE) {
        return Ok(Placed::OtherVolume);
    }
    if !exists(dest) || !exists(from) {
        return Err(format!("The item could not be moved: {error}"));
    }
    match policy {
        Policy::Skip => Ok(Placed::Skipped),
        Policy::Overwrite => overwrite(from, dest),
        Policy::Rename => {
            let is_dir = from.is_dir();
            for n in 2..MAX_NUMBERED {
                let candidate = numbered(dest, is_dir, n);
                match rename_new(from, &candidate) {
                    Ok(()) => return Ok(Placed::At(candidate)),
                    Err(_) if exists(&candidate) => {}
                    Err(e) => return Err(format!("The item could not be moved: {e}")),
                }
            }
            Err("No free name is left".to_string())
        }
    }
}

/// A new empty folder inside `parent`.
fn staging_dir(parent: &Path) -> Result<PathBuf, String> {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|e| e.to_string())?;
    let dir = parent.join(format!(".ferrum-restore-{}", hex::encode(random)));
    std::fs::create_dir(&dir)
        .map_err(|e| format!("A temporary folder could not be created: {e}"))?;
    Ok(dir)
}

/// The user chose Overwrite for this conflict. A file replaces a file; a folder is merged into a
/// folder by the move engine (as a move with Overwrite does). Anything else is refused.
fn overwrite(from: &Path, dest: &Path) -> Result<Placed, String> {
    crate::protected_dirs::check_write_source(&dest.to_string_lossy()).map_err(|e| e.message)?;
    let meta = |p: &Path| std::fs::symlink_metadata(p).map_err(|e| e.to_string());
    let (source, target) = (meta(from)?, meta(dest)?);
    if !source.is_dir() && !target.is_dir() {
        // `std::fs::rename` replaces an existing file in one step.
        return std::fs::rename(from, dest)
            .map(|()| Placed::At(dest.to_path_buf()))
            .map_err(|e| format!("The existing file could not be replaced: {e}"));
    }
    let real_folder = |m: &std::fs::Metadata| m.is_dir() && !super::is_reparse(m);
    if !real_folder(&source) || !real_folder(&target) {
        return Err("A file or link with this name is in the way; use Auto-Rename".to_string());
    }
    let (Some(parent), Some(name)) = (dest.parent(), dest.file_name()) else {
        return Err("Invalid destination".to_string());
    };
    // Beside the destination: after a crash the content is in plain sight, not hidden in the bin.
    let stage = staging_dir(parent)?;
    let staged = stage.join(name);
    if let Err(e) = std::fs::rename(from, &staged) {
        let _ = std::fs::remove_dir(&stage);
        return Err(format!("The item could not be prepared: {e}"));
    }
    let result = move_one(&staged, parent, ConflictPolicy::Overwrite, false);
    if result.is_err() && exists(&staged) {
        // The engine keeps the source on any failure: put it back in the bin.
        let _ = rename_new(&staged, from);
    }
    let _ = std::fs::remove_dir(&stage);
    result.map(|()| Placed::At(dest.to_path_buf()))
}

/// One item through the move engine.
fn move_one(
    source: &Path,
    target_dir: &Path,
    policy: ConflictPolicy,
    force_fallback: bool,
) -> Result<(), String> {
    let outcome = crate::move_engine::run_move(
        &[source.to_string_lossy().into_owned()],
        &target_dir.to_string_lossy(),
        policy,
        &CancelToken::default(),
        &|_| {},
        force_fallback,
    );
    match outcome.failures.first() {
        Some(failed) => Err(failed.message.clone()),
        None if outcome.moved == 1 && !outcome.cancelled => Ok(()),
        None => Err("The item was not moved".to_string()),
    }
}

/// Restore to another volume.
fn place_across(
    entry: &Entry,
    dest: &Path,
    policy: Policy,
    force_fallback: bool,
) -> Result<Placed, String> {
    if entry.is_link {
        return Err("A link can only be restored to its original drive".to_string());
    }
    // Decided before the content is moved.
    if policy == Policy::Skip && exists(dest) {
        return Ok(Placed::Skipped);
    }
    let parent = dest.parent().ok_or("No parent folder")?;
    let name = entry.content_path.file_name().ok_or("Invalid entry")?;
    let stage = staging_dir(parent)?;
    let staged = stage.join(name);
    if let Err(message) = move_one(
        &entry.content_path,
        &stage,
        ConflictPolicy::Ask,
        force_fallback,
    ) {
        // Nothing in the staging folder is deleted: if removing `$R` failed half way, the copy
        // there is the only complete one.
        return Err(match std::fs::remove_dir(&stage) {
            Ok(()) => message,
            Err(_) => format!("{message}. A copy may be left in {}", stage.display()),
        });
    }
    match place(&staged, dest, policy) {
        Ok(Placed::At(path)) => {
            let _ = std::fs::remove_dir(&stage);
            Ok(Placed::At(path))
        }
        Ok(_) => Err(format!(
            "The name appeared while restoring; the item is at {}",
            staged.display()
        )),
        Err(message) => Err(format!("{message}. The item is at {}", staged.display())),
    }
}
