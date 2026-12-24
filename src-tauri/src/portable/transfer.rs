//! Copy between a device and the disk, and "open" (copy to the temp folder).
//!
//! To disk: every file is written to a new temporary file in its target folder and renamed
//! without replacing (replacing only when the user chose Overwrite). Cancel, unplug, timeout,
//! size mismatch and a full disk remove the temporary file. Each destination passes the same
//! gates as a normal copy target.
//!
//! To device: nothing is overwritten (Skip or Keep both) and nothing is ever deleted. A
//! cancelled or failed transfer cancels the stream; an object of that name still there afterwards
//! is only named to the user.

use super::{
    Folder, MAX_DEPTH, Node, PortError, Portable, ROOT_OBJECT, Rows, WriteStream,
    incomplete_message, location, names,
};
use crate::copy_engine::{Conflict, ConflictPolicy, CopyPlan};
use crate::domain::OperationState;
use crate::domain::{ErrorCode, FsError, OperationFailure, OperationKind, OperationProgress};
use crate::ops::CancelToken;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Files and folders in one copy.
pub const MAX_JOB_ITEMS: usize = 200_000;
/// Cap of an object whose size the device does not report.
const MAX_UNKNOWN_SIZE: u64 = 64 * 1024 * 1024 * 1024;
const DISK_CHUNK: usize = 256 * 1024;

#[derive(Debug, Default)]
pub struct Outcome {
    pub copied_files: u64,
    pub copied_bytes: u64,
    pub skipped: u64,
    pub failures: Vec<OperationFailure>,
    pub cancelled: bool,
    /// Objects that may be left on the device; reported after the errors that caused them.
    notes: Vec<OperationFailure>,
    /// Time spent looking for them.
    checked: std::time::Duration,
}

impl Outcome {
    fn fail(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.failures.push(OperationFailure {
            path: path.into(),
            message: message.into(),
        });
    }
}

fn io(message: impl Into<String>) -> FsError {
    FsError::new(ErrorCode::Io, message)
}

fn cancelled() -> FsError {
    PortError::Cancelled.into()
}

/// Errors after which nothing else of the job can work.
fn fatal(e: &FsError) -> bool {
    e.code == ErrorCode::Cancelled
        || e.message == super::FULL
        || e.message == super::DISCONNECTED
        || e.message == super::RESET
}

/// Longest path Explorer and most programs can use.
const MAX_PATH_UNITS: usize = 259;
/// `\.ferrum-part-<16 hex>.tmp`
const TEMP_UNITS: usize = 34;

/// Refused before anything is downloaded.
fn check_length(dir: &Path, dest: &Path) -> Result<(), FsError> {
    let units = |p: &Path| p.to_string_lossy().encode_utf16().count();
    if units(dest) > MAX_PATH_UNITS || units(dir) + TEMP_UNITS > MAX_PATH_UNITS {
        return Err(FsError::new(
            ErrorCode::InvalidPath,
            "The path is too long (over 259 characters). Choose a shorter target folder.",
        ));
    }
    Ok(())
}

struct Progress<'a> {
    report: &'a dyn Fn(OperationProgress),
    total_bytes: u64,
    total_files: u64,
    bytes: u64,
    files: u64,
    current: String,
}

impl Progress<'_> {
    fn emit(&self) {
        (self.report)(OperationProgress {
            operation_id: String::new(),
            kind: OperationKind::Copy,
            state: OperationState::Running,
            processed_bytes: self.bytes,
            total_bytes: Some(self.total_bytes),
            processed_files: self.files,
            total_files: Some(self.total_files),
            current_path: Some(self.current.clone()),
            rate_bytes_per_sec: None,
            error: None,
            failures: Vec::new(),
            queued_at_ms: None,
            finished_at_ms: None,
        });
    }
}

// ── Device -> disk ──────────────────────────────────────────────────────

/// A device subtree, listed once before anything is written.
pub struct Tree {
    pub node: Node,
    pub children: Vec<Tree>,
}

#[derive(Default)]
pub struct Walked {
    pub roots: Vec<Tree>,
    pub files: u64,
    pub bytes: u64,
    /// Folders that could not be listed completely.
    pub failures: Vec<OperationFailure>,
}

/// The subtrees of the rows the webview chose (opaque ids of earlier listings).
///
/// `whole_folder`: the rows are everything the folder shows (select all), so what its listing lost
/// is missing from the copy. Chosen single rows are complete by themselves.
pub fn walk(
    portable: &Portable,
    ids: &[String],
    whole_folder: bool,
    cancel: &CancelToken,
) -> Result<Walked, FsError> {
    let mut walked = Walked::default();
    let mut folders = std::collections::HashMap::new();
    let mut seen = HashSet::new();
    let mut count = 0;
    let mut taken = HashSet::new();
    for id in ids {
        let node = portable
            .node(id)
            .ok_or_else(|| FsError::from(PortError::NotFound))?;
        // Chosen rows come from one folder, where names are already unique.
        if !taken.insert(names::key(&node.name)) {
            continue;
        }
        // Looked up once per folder: the rows of a large selection share it.
        let folder = folders
            .entry((node.device.clone(), node.parent.clone()))
            .or_insert_with(|| portable.path_of(&node.device, &node.parent))
            .clone();
        // The folder the chosen rows came from may itself be incomplete.
        if whole_folder
            && let Some((skipped, truncated)) = portable.listing_gap(&node.device, &node.parent)
            && seen.insert(format!("\0{}", node.parent))
        {
            walked.failures.push(OperationFailure {
                path: folder.clone(),
                message: incomplete_message(skipped, truncated),
            });
        }
        let path = location::join(&folder, &node.name);
        if let Some(tree) = walk_node(
            portable,
            node,
            path,
            0,
            &mut seen,
            &mut count,
            &mut walked,
            cancel,
        )? {
            walked.roots.push(tree);
        }
    }
    Ok(walked)
}

#[allow(clippy::too_many_arguments)]
fn walk_node(
    portable: &Portable,
    node: Node,
    path: String,
    depth: usize,
    seen: &mut HashSet<String>,
    count: &mut usize,
    walked: &mut Walked,
    cancel: &CancelToken,
) -> Result<Option<Tree>, FsError> {
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    // A hostile device may answer with a cycle.
    if depth > MAX_DEPTH || !seen.insert(node.object.clone()) {
        walked.failures.push(OperationFailure {
            path,
            message: "Folder is nested too deeply or contains itself".to_string(),
        });
        return Ok(None);
    }
    *count += 1;
    if *count > MAX_JOB_ITEMS {
        return Err(io("Too many items to copy at once"));
    }
    let mut children = Vec::new();
    if node.is_dir {
        portable.check(&node.device, node.generation)?;
        match portable.list_folder(&node.device, &node.object, cancel) {
            Ok(rows) => {
                if rows.incomplete() {
                    walked.failures.push(OperationFailure {
                        path: path.clone(),
                        message: incomplete_message(rows.skipped, rows.truncated),
                    });
                }
                for child in rows.nodes {
                    let inside = location::join(&path, &child.name);
                    if let Some(tree) = walk_node(
                        portable,
                        child,
                        inside,
                        depth + 1,
                        seen,
                        count,
                        walked,
                        cancel,
                    )? {
                        children.push(tree);
                    }
                }
            }
            Err(e @ (PortError::Cancelled | PortError::Disconnected | PortError::Reset)) => {
                return Err(e.into());
            }
            Err(e) => walked.failures.push(OperationFailure {
                path,
                message: FsError::from(e).message,
            }),
        }
    } else {
        walked.files += 1;
        walked.bytes = walked.bytes.saturating_add(node.size.unwrap_or(0));
    }
    Ok(Some(Tree { node, children }))
}

fn modified_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// Totals and the files that already exist in `target`. Writes nothing.
pub fn plan_from(walked: &Walked, target: &Path) -> CopyPlan {
    fn visit(tree: &Tree, dir: &Path, plan: &mut CopyPlan) {
        let dest = dir.join(&tree.node.name);
        if tree.node.is_dir {
            for child in &tree.children {
                visit(child, &dest, plan);
            }
        } else if let Ok(meta) = std::fs::symlink_metadata(&dest) {
            plan.conflicts.push(Conflict {
                source: tree.node.name.clone(),
                dest: dest.to_string_lossy().into_owned(),
                source_modified_ms: tree.node.modified_ms,
                dest_modified_ms: modified_ms(&meta),
            });
        }
    }
    let mut plan = CopyPlan {
        total_files: walked.files,
        total_bytes: walked.bytes,
        conflicts: Vec::new(),
    };
    for tree in &walked.roots {
        visit(tree, target, &mut plan);
    }
    plan
}

/// Same gates as any other copy target, for every entry that would be created.
fn gate(dest: &Path) -> Result<(), FsError> {
    crate::ipc::check_write_target(&dest.to_string_lossy())
}

fn is_plain_dir(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.is_dir() && meta.file_attributes() & 0x400 == 0
    }
    #[cfg(not(windows))]
    {
        meta.is_dir()
    }
}

/// The first `name (n)` that does not exist in `dir`.
fn free_name(dir: &Path, name: &str) -> Result<PathBuf, FsError> {
    (2..10_000)
        .map(|n| dir.join(names::numbered(name, n)))
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .ok_or_else(|| io("No free name for this file"))
}

/// Removed on every way out unless the rename succeeded.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn temp_file(dir: &Path) -> Result<(TempFile, std::fs::File), FsError> {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|e| io(format!("Temporary name: {e}")))?;
    let path = dir.join(format!(".ferrum-part-{}.tmp", hex::encode(random)));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(FsError::from)?;
    Ok((TempFile(path), file))
}

fn disk_error(e: std::io::Error) -> FsError {
    if e.kind() == std::io::ErrorKind::StorageFull {
        io("The disk is full")
    } else {
        e.into()
    }
}

/// Stream one object into `file`. The size the device reported must match what arrives.
pub(super) fn receive(
    portable: &Portable,
    node: &Node,
    file: &mut dyn Write,
    limit: u64,
    cancel: &CancelToken,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<(), FsError> {
    let pnp = portable.pnp(&node.device)?;
    portable.check(&node.device, node.generation)?;
    let explain = |e| FsError::from(portable.explain(&node.device, e));
    let mut stream = super::retry_busy(cancel, || {
        portable.backend().open_read(&pnp, &node.object, cancel)
    })
    .map_err(explain)?;
    let limit = node.size.unwrap_or(limit).min(limit);
    let mut buf = vec![0u8; DISK_CHUNK];
    let mut total = 0u64;
    loop {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let n = stream.read(&mut buf, cancel).map_err(explain)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > limit {
            return Err(io("The device sent more data than the file size"));
        }
        file.write_all(&buf[..n.min(buf.len())])
            .map_err(disk_error)?;
        on_bytes(n as u64);
    }
    if node.size.is_some_and(|size| size != total) {
        // An unplugged phone often just ends the stream early.
        return Err(
            match portable.explain(&node.device, PortError::Other(String::new())) {
                PortError::Disconnected => PortError::Disconnected.into(),
                _ => io("The file arrived incomplete (size does not match)"),
            },
        );
    }
    file.flush().map_err(disk_error)
}

enum Target {
    Skip,
    New(PathBuf),
    Replace(PathBuf),
}

fn decide(dir: &Path, node: &Node, policy: ConflictPolicy) -> Result<Target, FsError> {
    let dest = dir.join(&node.name);
    let Ok(meta) = std::fs::symlink_metadata(&dest) else {
        return Ok(Target::New(dest));
    };
    let replace = |dest: PathBuf| {
        if meta.is_dir() {
            Err(io("A folder with this name already exists"))
        } else {
            Ok(Target::Replace(dest))
        }
    };
    match policy {
        ConflictPolicy::Skip => Ok(Target::Skip),
        ConflictPolicy::RenameAuto => free_name(dir, &node.name).map(Target::New),
        ConflictPolicy::Overwrite => replace(dest),
        ConflictPolicy::OverwriteOlder if node.modified_ms > modified_ms(&meta) => replace(dest),
        ConflictPolicy::OverwriteOlder => Ok(Target::Skip),
        ConflictPolicy::Ask => Err(FsError::new(
            ErrorCode::AlreadyExists,
            "A file with this name already exists",
        )),
    }
}

fn file_from_device(
    portable: &Portable,
    node: &Node,
    dir: &Path,
    policy: ConflictPolicy,
    cancel: &CancelToken,
    progress: &mut Progress,
    outcome: &mut Outcome,
) -> Result<(), FsError> {
    let (dest, replace) = match decide(dir, node, policy)? {
        Target::Skip => {
            outcome.skipped += 1;
            return Ok(());
        }
        Target::New(dest) => (dest, false),
        Target::Replace(dest) => (dest, true),
    };
    gate(&dest)?;
    check_length(dir, &dest)?;
    progress.current = dest.to_string_lossy().into_owned();
    let (temp, mut file) = temp_file(dir)?;
    let before = progress.bytes;
    receive(
        portable,
        node,
        &mut file,
        MAX_UNKNOWN_SIZE,
        cancel,
        &mut |n| {
            progress.bytes += n;
            progress.emit();
        },
    )?;
    if node.modified_ms > 0 {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_millis(node.modified_ms as u64);
        let _ = file.set_modified(at);
    }
    drop(file);
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    if replace {
        std::fs::rename(&temp.0, &dest).map_err(disk_error)?;
    } else {
        match crate::copy_native::rename_no_replace(&temp.0, &dest) {
            Ok(()) => {}
            // Appeared while we were copying: never replaced.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => match policy {
                ConflictPolicy::Skip => {
                    outcome.skipped += 1;
                    return Ok(());
                }
                ConflictPolicy::RenameAuto => {
                    crate::copy_native::rename_no_replace(&temp.0, &free_name(dir, &node.name)?)
                        .map_err(disk_error)?;
                }
                _ => return Err(e.into()),
            },
            Err(e) => return Err(disk_error(e)),
        }
    }
    outcome.copied_files += 1;
    outcome.copied_bytes += progress.bytes - before;
    Ok(())
}

/// The folder to write into: created, or an existing plain folder (never a junction or link,
/// which would lead outside the target).
fn folder_on_disk(
    dir: &Path,
    name: &str,
    policy: ConflictPolicy,
) -> Result<Option<PathBuf>, FsError> {
    let dest = dir.join(name);
    gate(&dest)?;
    match std::fs::symlink_metadata(&dest) {
        Ok(meta) if is_plain_dir(&meta) => Ok(Some(dest)),
        Ok(meta) if meta.is_dir() => Err(io("The target folder is a link and is not followed")),
        Ok(_) => match policy {
            ConflictPolicy::RenameAuto => {
                let free = free_name(dir, name)?;
                gate(&free)?;
                std::fs::create_dir(&free).map_err(disk_error)?;
                Ok(Some(free))
            }
            ConflictPolicy::Skip => Ok(None),
            _ => Err(io("A file with this folder's name already exists")),
        },
        Err(_) => {
            std::fs::create_dir(&dest).map_err(disk_error)?;
            Ok(Some(dest))
        }
    }
}

fn tree_from_device(
    portable: &Portable,
    tree: &Tree,
    dir: &Path,
    policy: ConflictPolicy,
    cancel: &CancelToken,
    progress: &mut Progress,
    outcome: &mut Outcome,
) -> Result<(), FsError> {
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let result = if tree.node.is_dir {
        match folder_on_disk(dir, &tree.node.name, policy) {
            Ok(Some(dest)) => {
                for child in &tree.children {
                    tree_from_device(portable, child, &dest, policy, cancel, progress, outcome)?;
                }
                Ok(())
            }
            Ok(None) => {
                outcome.skipped += 1;
                Ok(())
            }
            Err(e) => Err(e),
        }
    } else {
        let r = file_from_device(portable, &tree.node, dir, policy, cancel, progress, outcome);
        progress.files += 1;
        progress.emit();
        r
    };
    match result {
        Err(e) if fatal(&e) => Err(e),
        Err(e) => {
            outcome.fail(
                dir.join(&tree.node.name).to_string_lossy().into_owned(),
                e.message,
            );
            Ok(())
        }
        Ok(()) => Ok(()),
    }
}

/// Copy the chosen rows into `target` (an existing folder that already passed the gates).
pub fn copy_from_device(
    portable: &Portable,
    ids: &[String],
    whole_folder: bool,
    target: &Path,
    policy: ConflictPolicy,
    cancel: &CancelToken,
    report: &dyn Fn(OperationProgress),
) -> Outcome {
    let mut outcome = Outcome::default();
    let walked = match walk(portable, ids, whole_folder, cancel) {
        Ok(walked) => walked,
        Err(e) => {
            outcome.cancelled = cancel.is_cancelled();
            if !outcome.cancelled {
                outcome.fail(target.to_string_lossy().into_owned(), e.message);
            }
            return outcome;
        }
    };
    outcome.failures.extend(walked.failures.iter().cloned());
    let mut progress = Progress {
        report,
        total_bytes: walked.bytes,
        total_files: walked.files,
        bytes: 0,
        files: 0,
        current: String::new(),
    };
    for tree in &walked.roots {
        if let Err(e) = tree_from_device(
            portable,
            tree,
            target,
            policy,
            cancel,
            &mut progress,
            &mut outcome,
        ) {
            outcome.cancelled = cancel.is_cancelled();
            if !outcome.cancelled {
                outcome.fail(tree.node.name.clone(), e.message);
            }
            break;
        }
    }
    outcome
}

// ── Open ────────────────────────────────────────────────────────────────

/// Copy one object into a fresh folder of Ferrum's session temp area and mark it as downloaded.
/// The caller launches it through the confirmed shell path.
pub fn fetch_for_open(
    portable: &Portable,
    id: &str,
    temp: &crate::archive_open::OpenTemp,
    cancel: &CancelToken,
) -> Result<PathBuf, FsError> {
    let node = portable
        .node(id)
        .ok_or_else(|| FsError::from(PortError::NotFound))?;
    if node.is_dir {
        return Err(FsError::new(
            ErrorCode::InvalidPath,
            "A folder cannot be opened as a file",
        ));
    }
    if node.raw_name.chars().any(names::is_hidden_char) {
        return Err(FsError::new(
            ErrorCode::InvalidPath,
            "The file name contains hidden direction or formatting characters and was not opened",
        ));
    }
    let limit = crate::archive_open::MAX_OPEN_BYTES;
    if node.size.is_some_and(|s| s > limit) {
        return Err(io(format!(
            "The file is larger than {} MB, the limit for opening from a device. Copy it instead.",
            limit / (1024 * 1024)
        )));
    }
    let session = temp.ensure_session().map_err(|e| io(e.message))?;
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|e| io(format!("Temporary name: {e}")))?;
    let dir = session.join(format!("device-{}", hex::encode(random)));
    std::fs::create_dir(&dir).map_err(FsError::from)?;
    let dest = dir.join(&node.name);
    if let Err(e) = check_length(&dir, &dest) {
        let _ = std::fs::remove_dir(&dir);
        return Err(e);
    }
    let result = (|| {
        let (part, mut file) = temp_file(&dir)?;
        receive(portable, &node, &mut file, limit, cancel, &mut |_| {})?;
        drop(file);
        mark_downloaded(&part.0)?;
        crate::copy_native::rename_no_replace(&part.0, &dest).map_err(disk_error)
    })();
    match result {
        Ok(()) => Ok(dest),
        Err(e) => {
            let _ = std::fs::remove_dir(&dir);
            Err(e)
        }
    }
}

/// Mark of the Web (zone 3, Internet). A volume that cannot hold it refuses the open.
#[cfg(windows)]
fn mark_downloaded(path: &Path) -> Result<(), FsError> {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    std::fs::write(PathBuf::from(stream), "[ZoneTransfer]\r\nZoneId=3\r\n").map_err(|e| {
        io(format!(
            "The file could not be marked as coming from another device, so it was not opened: {e}"
        ))
    })
}

#[cfg(not(windows))]
fn mark_downloaded(_path: &Path) -> Result<(), FsError> {
    Ok(())
}

// ── Disk -> device ──────────────────────────────────────────────────────

pub struct Local {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: i64,
    pub children: Vec<Local>,
}

#[derive(Default)]
pub struct LocalWalk {
    pub roots: Vec<Local>,
    pub files: u64,
    pub bytes: u64,
    pub failures: Vec<OperationFailure>,
}

/// The source trees, without following any link. `sources` already passed the read gate.
pub fn walk_local(sources: &[String], cancel: &CancelToken) -> Result<LocalWalk, FsError> {
    let mut walk = LocalWalk::default();
    let mut count = 0;
    for source in sources {
        if let Some(tree) = local_node(Path::new(source), 0, &mut count, &mut walk, cancel)? {
            walk.roots.push(tree);
        }
    }
    Ok(walk)
}

fn local_node(
    path: &Path,
    depth: usize,
    count: &mut usize,
    walk: &mut LocalWalk,
    cancel: &CancelToken,
) -> Result<Option<Local>, FsError> {
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    *count += 1;
    if *count > MAX_JOB_ITEMS {
        return Err(io("Too many items to copy at once"));
    }
    let shown = path.to_string_lossy().into_owned();
    let mut skip = |message: String| {
        walk.failures.push(OperationFailure {
            path: shown.clone(),
            message,
        });
        Ok(None)
    };
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) => return skip(e.to_string()),
    };
    if meta.file_type().is_symlink() || (meta.is_dir() && !is_plain_dir(&meta)) {
        return skip("Links are not copied to a device".to_string());
    }
    if depth >= MAX_DEPTH {
        return skip("Folder is nested too deeply for a device".to_string());
    }
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return skip("A drive cannot be copied as a whole; choose its folders".to_string());
    };
    let mut children = Vec::new();
    if meta.is_dir() {
        let entries = match std::fs::read_dir(path) {
            Ok(entries) => entries,
            Err(e) => return skip(e.to_string()),
        };
        for entry in entries {
            match entry {
                Ok(entry) => {
                    if let Some(child) = local_node(&entry.path(), depth + 1, count, walk, cancel)?
                    {
                        children.push(child);
                    }
                }
                Err(e) => walk.failures.push(OperationFailure {
                    path: shown.clone(),
                    message: e.to_string(),
                }),
            }
        }
    } else if meta.is_file() {
        walk.files += 1;
        walk.bytes = walk.bytes.saturating_add(meta.len());
    } else {
        return skip("Not a regular file".to_string());
    }
    Ok(Some(Local {
        path: path.to_path_buf(),
        name,
        is_dir: meta.is_dir(),
        size: meta.len(),
        modified_ms: modified_ms(&meta),
        children,
    }))
}

/// What a device folder holds, by name key (the device's own names).
struct Existing {
    taken: HashSet<String>,
    dirs: HashMap<String, String>,
    modified: HashMap<String, i64>,
    ids: HashSet<String>,
}

fn existing(
    portable: &Portable,
    folder: &Folder,
    object: &str,
    cancel: &CancelToken,
) -> Result<Existing, FsError> {
    portable.check(&folder.device, folder.generation)?;
    let rows: Rows = portable
        .list_folder(&folder.device, object, cancel)
        .map_err(FsError::from)?;
    // A listing with gaps cannot tell what exists, so nothing is written there.
    if rows.incomplete() {
        return Err(io(format!(
            "Nothing was written: the device folder could not be read completely ({})",
            incomplete_message(rows.skipped, rows.truncated)
        )));
    }
    let mut out = Existing {
        taken: HashSet::new(),
        dirs: HashMap::new(),
        modified: HashMap::new(),
        ids: HashSet::new(),
    };
    for n in rows.nodes {
        for name in [&n.raw_name, &n.name] {
            out.taken.insert(names::key(name));
            out.modified.insert(names::key(name), n.modified_ms);
            if n.is_dir {
                out.dirs.insert(names::key(name), n.object.clone());
            }
        }
        out.ids.insert(n.object);
    }
    Ok(out)
}

/// The folder `path` of a device that takes files: inside a storage.
pub fn device_target(
    portable: &Portable,
    path: &str,
    cancel: &CancelToken,
) -> Result<Folder, FsError> {
    let folder = portable.folder(path, cancel)?;
    if folder.is_device_root || folder.object == ROOT_OBJECT {
        return Err(FsError::new(
            ErrorCode::InvalidPath,
            "Open a storage of the device first",
        ));
    }
    Ok(folder)
}

/// Totals and the files that already exist in the device folder. Writes nothing.
pub fn plan_to(
    portable: &Portable,
    walk: &LocalWalk,
    target_path: &str,
    cancel: &CancelToken,
) -> Result<CopyPlan, FsError> {
    fn visit(
        portable: &Portable,
        folder: &Folder,
        object: &str,
        shown: &str,
        items: &[Local],
        plan: &mut CopyPlan,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        let have = existing(portable, folder, object, cancel)?;
        for item in items {
            let key = names::key(&item.name);
            let dest = location::join(shown, &item.name);
            if item.is_dir
                && let Some(child) = have.dirs.get(&key)
            {
                visit(portable, folder, child, &dest, &item.children, plan, cancel)?;
            } else if !item.is_dir && have.taken.contains(&key) {
                plan.conflicts.push(Conflict {
                    source: item.path.to_string_lossy().into_owned(),
                    dest,
                    source_modified_ms: item.modified_ms,
                    dest_modified_ms: have.modified.get(&key).copied().unwrap_or(0),
                });
            }
        }
        Ok(())
    }
    let folder = device_target(portable, target_path, cancel)?;
    let mut plan = CopyPlan {
        total_files: walk.files,
        total_bytes: walk.bytes,
        conflicts: Vec::new(),
    };
    visit(
        portable,
        &folder,
        &folder.object,
        target_path,
        &walk.roots,
        &mut plan,
        cancel,
    )?;
    Ok(plan)
}

/// Time one copy may spend looking for leftovers, however many of its uploads fail.
const CHECK_BUDGET: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 500 } else { 5_000 });

/// After a failed transfer, say so when an object of that name is on the device now. Nothing on
/// a device is ever deleted: cancelling the stream is what drops an unfinished object.
fn leftover_note(
    portable: &Portable,
    folder: &Folder,
    parent: &str,
    name: &str,
    have: &Existing,
    checked: &mut std::time::Duration,
) -> Option<String> {
    let unknown = || {
        Some(format!(
            "The device could not be checked: \"{name}\" may be incomplete there"
        ))
    };
    let Some(left) = CHECK_BUDGET.checked_sub(*checked).filter(|t| !t.is_zero()) else {
        return unknown();
    };
    // A token of its own (the job's may be cancelled already), cancelled when time is up.
    let token = CancelToken::default();
    let (done, waiting) = std::sync::mpsc::channel::<()>();
    let timer = token.clone();
    std::thread::spawn(move || {
        if waiting.recv_timeout(left) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            timer.cancel();
        }
    });
    let started = std::time::Instant::now();
    let listing = portable.backend().list(&folder.pnp, parent, &token);
    *checked += started.elapsed();
    drop(done);
    match listing {
        Ok(now) => now
            .objects
            .iter()
            .any(|o| !o.is_dir && o.name == name && !have.ids.contains(&o.id))
            .then(|| format!("\"{name}\" is on the device and may be incomplete; check it there")),
        Err(_) => unknown(),
    }
}

fn send(
    stream: &mut dyn WriteStream,
    file: &mut std::fs::File,
    size: u64,
    cancel: &CancelToken,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<(), Result<PortError, FsError>> {
    let chunk = stream.chunk_size().clamp(4 * 1024, 4 * 1024 * 1024);
    let mut buf = vec![0u8; chunk];
    let mut left = size;
    while left > 0 {
        if cancel.is_cancelled() {
            return Err(Ok(PortError::Cancelled));
        }
        let want = chunk.min(usize::try_from(left).unwrap_or(chunk));
        file.read_exact(&mut buf[..want])
            .map_err(|e| Err(io(format!("The source changed or cannot be read: {e}"))))?;
        stream.write(&buf[..want], cancel).map_err(Ok)?;
        left -= want as u64;
        on_bytes(want as u64);
    }
    if file.read(&mut buf[..1]).map_err(|e| Err(e.into()))? != 0 {
        return Err(Err(io("The source file grew while it was being copied")));
    }
    stream.commit(cancel).map_err(Ok)
}

#[allow(clippy::too_many_arguments)]
fn file_to_device(
    portable: &Portable,
    folder: &Folder,
    parent: &str,
    item: &Local,
    name: &str,
    have: &Existing,
    cancel: &CancelToken,
    progress: &mut Progress,
    outcome: &mut Outcome,
) -> Result<(), FsError> {
    let explain = |e| FsError::from(portable.explain(&folder.device, e));
    let mut file = std::fs::File::open(&item.path).map_err(FsError::from)?;
    let size = file.metadata().map_err(FsError::from)?.len();
    progress.current = item.path.to_string_lossy().into_owned();
    portable.check(&folder.device, folder.generation)?;
    let note = |outcome: &mut Outcome| {
        if let Some(text) =
            leftover_note(portable, folder, parent, name, have, &mut outcome.checked)
        {
            outcome.notes.push(OperationFailure {
                path: item.path.to_string_lossy().into_owned(),
                message: text,
            });
        }
    };
    let mut stream = match portable
        .backend()
        .create_file(&folder.pnp, parent, name, size, cancel)
    {
        Ok(stream) => stream,
        Err(e) => {
            note(outcome);
            return Err(explain(e));
        }
    };
    let sent = send(stream.as_mut(), &mut file, size, cancel, &mut |n| {
        progress.bytes += n;
        progress.emit();
    });
    let Err(error) = sent else {
        return Ok(());
    };
    stream.abort();
    drop(stream);
    note(outcome);
    Err(match error {
        Ok(device) => explain(device),
        Err(local) => local,
    })
}

#[allow(clippy::too_many_arguments)]
fn folder_to_device(
    portable: &Portable,
    folder: &Folder,
    object: &str,
    items: &[Local],
    policy: ConflictPolicy,
    cancel: &CancelToken,
    progress: &mut Progress,
    outcome: &mut Outcome,
) -> Result<(), FsError> {
    let mut have = existing(portable, folder, object, cancel)?;
    for item in items {
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let key = names::key(&item.name);
        let result = (|| -> Result<(), FsError> {
            // An existing folder is merged into.
            if item.is_dir
                && let Some(child) = have.dirs.get(&key).cloned()
            {
                return folder_to_device(
                    portable,
                    folder,
                    &child,
                    &item.children,
                    policy,
                    cancel,
                    progress,
                    outcome,
                );
            }
            let mut name = item.name.clone();
            if have.taken.contains(&key) {
                match policy {
                    ConflictPolicy::Skip => {
                        outcome.skipped += 1;
                        return Ok(());
                    }
                    ConflictPolicy::RenameAuto => {
                        name = (2..10_000)
                            .map(|n| names::numbered(&item.name, n))
                            .find(|n| !have.taken.contains(&names::key(n)))
                            .ok_or_else(|| io("No free name for this file"))?;
                    }
                    _ => {
                        return Err(FsError::new(
                            ErrorCode::AlreadyExists,
                            "A file with this name already exists on the device",
                        ));
                    }
                }
            }
            have.taken.insert(names::key(&name));
            if item.is_dir {
                portable.check(&folder.device, folder.generation)?;
                let child = portable
                    .backend()
                    .create_folder(&folder.pnp, object, &name, cancel)
                    .map_err(|e| FsError::from(portable.explain(&folder.device, e)))?;
                folder_to_device(
                    portable,
                    folder,
                    &child,
                    &item.children,
                    policy,
                    cancel,
                    progress,
                    outcome,
                )
            } else {
                let before = progress.bytes;
                file_to_device(
                    portable, folder, object, item, &name, &have, cancel, progress, outcome,
                )?;
                outcome.copied_files += 1;
                outcome.copied_bytes += progress.bytes - before;
                Ok(())
            }
        })();
        if !item.is_dir {
            progress.files += 1;
            progress.emit();
        }
        match result {
            Err(e) if fatal(&e) => return Err(e),
            Err(e) => outcome.fail(item.path.to_string_lossy().into_owned(), e.message),
            Ok(()) => {}
        }
    }
    Ok(())
}

/// Copy `sources` into the device folder `target_path`. Never overwrites.
pub fn copy_to_device(
    portable: &Portable,
    sources: &[String],
    target_path: &str,
    policy: ConflictPolicy,
    cancel: &CancelToken,
    report: &dyn Fn(OperationProgress),
) -> Outcome {
    let mut outcome = Outcome::default();
    let result = (|| -> Result<(), FsError> {
        let walk = walk_local(sources, cancel)?;
        outcome.failures.extend(walk.failures.iter().cloned());
        let folder = device_target(portable, target_path, cancel)?;
        let mut progress = Progress {
            report,
            total_bytes: walk.bytes,
            total_files: walk.files,
            bytes: 0,
            files: 0,
            current: String::new(),
        };
        folder_to_device(
            portable,
            &folder,
            &folder.object,
            &walk.roots,
            policy,
            cancel,
            &mut progress,
            &mut outcome,
        )
    })();
    if let Err(e) = result {
        outcome.cancelled = cancel.is_cancelled();
        if !outcome.cancelled {
            outcome.fail(target_path, e.message);
        }
    }
    // The errors first: an unplug must read as one.
    let notes = std::mem::take(&mut outcome.notes);
    outcome.failures.extend(notes);
    outcome
}
