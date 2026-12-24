//! FER-601: the Recycle Bin view (list, restore, permanent delete, empty).
//!
//! The listing is our own reader of `<drive>:\$Recycle.Bin\<current user SID>\$I*`: only the SID
//! folder of the user running Ferrum is ever opened. Each deleted item is a pair: `$I<name>` (what
//! it was, where it lived, when it was deleted) and `$R<name>` (the content).
//!
//! Security rules:
//! - the webview gets opaque ids only. Every action scans the bin again and finds the entry by id,
//!   so a path never comes from the caller ([`resolve_ids`]);
//! - entry names are strict ([`entry_suffix`]), neither the bin folder nor a `$I` file may be a
//!   reparse point, and `$R` is never followed;
//! - the original path stored in `$I` is untrusted data ([`check_original_path`]);
//! - a restore never replaces anything unless the user chose Overwrite for that very conflict;
//! - `$I` is removed only after `$R` was moved or deleted.
//!
//! The bin roots are a parameter, so every test runs on a fake bin in a temp folder.

pub mod commands;
mod restore;
mod system;

pub use restore::{Policy, RestoreConflict, RestorePlan, RestoreReport, plan_restore, restore};

use crate::domain::{ErrorCode, FsError};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const BIN_FOLDER: &str = "$Recycle.Bin";
/// Version 1 (Vista to 8.1): header, then a fixed 260 UTF-16 unit path.
const INFO_V1_LEN: usize = 24 + 520;
/// Longest NT path, in UTF-16 units including the NUL.
const MAX_PATH_UNITS: usize = 32_768;
/// The largest `$I` file that can be valid; nothing longer is read.
pub const MAX_INFO_LEN: usize = 28 + 2 * MAX_PATH_UNITS;
/// Entries listed from all bins together.
const MAX_ENTRIES: usize = 100_000;
/// 100 ns ticks between 1601-01-01 and 1970-01-01.
const FILETIME_UNIX_EPOCH: u64 = 116_444_736_000_000_000;

/// The content of one `$I` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoRecord {
    pub size: u64,
    pub deleted_ms: i64,
    pub original_path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoError {
    Truncated,
    TooLarge,
    Version,
    /// The length does not match the content, or the NUL terminator is wrong.
    Length,
    /// Not valid UTF-16.
    Encoding,
}

fn u64_at(data: &[u8], at: usize) -> Result<u64, InfoError> {
    let bytes = data.get(at..at + 8).ok_or(InfoError::Truncated)?;
    Ok(u64::from_le_bytes(bytes.try_into().expect("8 bytes")))
}

/// Parse a `$I` file, version 1 or 2. Never panics on malformed input.
pub fn parse_info(data: &[u8]) -> Result<InfoRecord, InfoError> {
    if data.len() > MAX_INFO_LEN {
        return Err(InfoError::TooLarge);
    }
    let version = u64_at(data, 0)?;
    let size = u64_at(data, 8)?;
    let filetime = u64_at(data, 16)?;
    let units: Vec<u16> = match version {
        1 => {
            if data.len() < INFO_V1_LEN {
                return Err(InfoError::Truncated);
            }
            if data.len() != INFO_V1_LEN {
                return Err(InfoError::Length);
            }
            let all = utf16_units(&data[24..]);
            let end = all.iter().position(|u| *u == 0).ok_or(InfoError::Length)?;
            all[..end].to_vec()
        }
        2 => {
            let raw = data.get(24..28).ok_or(InfoError::Truncated)?;
            let count = u32::from_le_bytes(raw.try_into().expect("4 bytes")) as usize;
            if count == 0 || count > MAX_PATH_UNITS {
                return Err(InfoError::Length);
            }
            let path = data.get(28..).ok_or(InfoError::Truncated)?;
            if path.len() < count * 2 {
                return Err(InfoError::Truncated);
            }
            if path.len() != count * 2 {
                return Err(InfoError::Length);
            }
            let mut all = utf16_units(path);
            if all.pop() != Some(0) || all.contains(&0) {
                return Err(InfoError::Length);
            }
            all
        }
        _ => return Err(InfoError::Version),
    };
    if units.is_empty() {
        return Err(InfoError::Length);
    }
    let original_path = String::from_utf16(&units).map_err(|_| InfoError::Encoding)?;
    let ms = filetime.saturating_sub(FILETIME_UNIX_EPOCH) / 10_000;
    Ok(InfoRecord {
        size,
        deleted_ms: i64::try_from(ms).unwrap_or(0),
        original_path,
    })
}

fn utf16_units(bytes: &[u8]) -> Vec<u16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect()
}

/// The part shared by `$I<suffix>` and `$R<suffix>`: six ASCII letters or digits and, optionally,
/// one extension. No separator, no stream, no second dot (so no `..`), no trailing dot or space.
pub fn entry_suffix<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    let suffix = name.strip_prefix(prefix)?;
    let stem = suffix.get(..6)?;
    if !stem.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let rest = &suffix[6..];
    if !rest.is_empty() {
        let extension = rest.strip_prefix('.')?;
        let bad = |c: char| c.is_control() || "\\/:*?\"<>|.".contains(c);
        if extension.is_empty()
            || extension.len() > 255
            || extension.ends_with(' ')
            || extension.chars().any(bad)
        {
            return None;
        }
    }
    Some(suffix)
}

/// The bin of one volume for one user.
#[derive(Debug, Clone)]
pub struct BinRoot {
    /// The volume root, `C:\` (a temp folder in tests).
    volume: PathBuf,
    /// `<volume>\$Recycle.Bin\<SID>`.
    dir: PathBuf,
}

impl BinRoot {
    /// `None` when `sid` is not a string SID (it becomes a path component).
    pub fn new(volume: impl Into<PathBuf>, sid: &str) -> Option<BinRoot> {
        let digits = sid.strip_prefix("S-1-")?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
            return None;
        }
        let volume = volume.into();
        let dir = volume.join(BIN_FOLDER).join(sid);
        Some(BinRoot { volume, dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Both folders exist and neither is a junction or symlink.
    fn usable(&self) -> bool {
        plain_dir(&self.volume.join(BIN_FOLDER)) && plain_dir(&self.dir)
    }
}

fn plain_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !is_reparse(&m))
}

#[cfg(windows)]
fn is_reparse(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_reparse(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// One deleted item found on disk. Never crosses IPC (see [`EntryDto`]).
#[derive(Debug, Clone)]
pub struct Entry {
    pub id: String,
    pub info_path: PathBuf,
    pub content_path: PathBuf,
    pub record: InfoRecord,
    pub is_dir: bool,
    /// `$R` is itself a junction or symlink.
    pub is_link: bool,
}

/// What the webview sees of an entry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryDto {
    pub id: String,
    pub name: String,
    pub original_path: String,
    /// Folder the item was deleted from.
    pub original_dir: String,
    pub deleted_ms: i64,
    pub size: u64,
    pub is_dir: bool,
}

/// `(folder, name)` of a stored original path, for display and as the restored name.
fn split_original(path: &str) -> (&str, &str) {
    match path.rfind('\\') {
        Some(at) => {
            let dir = &path[..at];
            // `C:\x` lives in `C:\`, not `C:`.
            let dir = if dir.ends_with(':') {
                &path[..=at]
            } else {
                dir
            };
            (dir, &path[at + 1..])
        }
        None => ("", path),
    }
}

impl Entry {
    pub fn name(&self) -> &str {
        split_original(&self.record.original_path).1
    }

    fn dto(&self) -> EntryDto {
        let (dir, name) = split_original(&self.record.original_path);
        EntryDto {
            id: self.id.clone(),
            name: name.to_string(),
            original_path: self.record.original_path.clone(),
            original_dir: dir.to_string(),
            deleted_ms: self.record.deleted_ms,
            size: self.record.size,
            is_dir: self.is_dir,
        }
    }
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub entries: Vec<EntryDto>,
    /// `$I` files that could not be read or parsed.
    pub unreadable: usize,
}

/// Read a `$I` file without following a link, never more than [`MAX_INFO_LEN`] (plus one byte).
fn read_info(path: &Path) -> Option<Vec<u8>> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || is_reparse(&meta) || meta.len() > MAX_INFO_LEN as u64 {
        return None;
    }
    let mut data = Vec::new();
    file.take(MAX_INFO_LEN as u64 + 1)
        .read_to_end(&mut data)
        .ok()?;
    Some(data)
}

/// Bound to the bin, the name and the `$I` content: a replaced entry gets another id.
fn entry_id(root: &BinRoot, name: &str, info: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(root.dir.to_string_lossy().as_bytes());
    hash.update([0]);
    hash.update(name.as_bytes());
    hash.update([0]);
    hash.update(info);
    hex::encode(&hash.finalize()[..16])
}

/// Every complete entry of `roots`, plus the number of `$I` files that could not be read. A `$I`
/// without its `$R` is not an entry (Explorer hides it too).
pub fn scan(roots: &[BinRoot]) -> (Vec<Entry>, usize) {
    let mut entries = Vec::new();
    let mut unreadable = 0;
    for root in roots.iter().filter(|r| r.usable()) {
        let Ok(listing) = std::fs::read_dir(&root.dir) else {
            continue;
        };
        for item in listing.flatten() {
            if entries.len() >= MAX_ENTRIES {
                break;
            }
            let file_name = item.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            let Some(suffix) = entry_suffix(name, "$I") else {
                continue;
            };
            let content_path = root.dir.join(format!("$R{suffix}"));
            let Ok(content) = std::fs::symlink_metadata(&content_path) else {
                continue;
            };
            let info_path = item.path();
            let parsed = read_info(&info_path)
                .and_then(|data| parse_info(&data).ok().map(|record| (data, record)));
            let Some((data, record)) = parsed else {
                unreadable += 1;
                continue;
            };
            entries.push(Entry {
                id: entry_id(root, name, &data),
                info_path,
                content_path,
                record,
                is_dir: content.is_dir(),
                is_link: is_reparse(&content),
            });
        }
    }
    (entries, unreadable)
}

pub fn list(roots: &[BinRoot]) -> Listing {
    let (entries, unreadable) = scan(roots);
    Listing {
        entries: entries.iter().map(Entry::dto).collect(),
        unreadable,
    }
}

fn gone() -> String {
    "This item is no longer in the Recycle Bin".to_string()
}

/// Find each id in a fresh scan of the bins, in the order asked, each at most once. An unknown,
/// malformed or stale id is a failure of that item alone.
pub fn resolve_ids(roots: &[BinRoot], ids: &[String]) -> Vec<(String, Result<Entry, String>)> {
    let mut by_id: HashMap<String, Entry> = scan(roots)
        .0
        .into_iter()
        .map(|e| (e.id.clone(), e))
        .collect();
    let mut seen = std::collections::HashSet::new();
    ids.iter()
        .filter(|id| seen.insert(id.as_str()))
        .map(|id| (id.clone(), by_id.remove(id).ok_or_else(gone)))
        .collect()
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemFailure {
    pub id: String,
    /// Original name; empty when the entry could not be found.
    pub name: String,
    pub message: String,
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteReport {
    pub deleted: usize,
    pub failed: Vec<ItemFailure>,
}

/// Delete entries for good: `$R` through the no-follow walker (`delete_jobs`), then `$I`.
pub fn delete(roots: &[BinRoot], ids: &[String]) -> DeleteReport {
    let mut report = DeleteReport::default();
    for (id, found) in resolve_ids(roots, ids) {
        let entry = match found {
            Ok(entry) => entry,
            Err(message) => {
                report.failed.push(ItemFailure {
                    id,
                    name: String::new(),
                    message,
                });
                continue;
            }
        };
        let content = entry.content_path.to_string_lossy().into_owned();
        let result = crate::delete_jobs::run_permanent(&[content], &|| false, &mut |_| {});
        let failure = match result.report.failed.into_iter().next() {
            Some(item) => Some(item.message),
            None if std::fs::symlink_metadata(&entry.content_path).is_ok() => {
                Some("The item could not be deleted".to_string())
            }
            None => std::fs::remove_file(&entry.info_path)
                .err()
                .map(|e| format!("Deleted, but its record stayed behind: {e}")),
        };
        match failure {
            None => report.deleted += 1,
            Some(message) => report.failed.push(ItemFailure {
                id,
                name: entry.name().to_string(),
                message,
            }),
        }
    }
    report
}

/// The shell calls, behind a seam so that no test ever empties a real bin.
pub trait BinShell {
    /// `SHEmptyRecycleBinW` for every drive; returns the HRESULT.
    fn empty_all(&self) -> i32;
    /// Tell the shell that a bin folder changed (refreshes the Recycle Bin icon).
    fn changed(&self, dir: &Path);
}

/// `E_UNEXPECTED`: what the shell answers when the bin is already empty.
const HRESULT_ALREADY_EMPTY: i32 = 0x8000_FFFF_u32 as i32;

pub fn empty(shell: &dyn BinShell) -> Result<(), FsError> {
    let _busy = crate::busy::enter(crate::busy::Job::RecycleBin); // FER-609
    match shell.empty_all() {
        0 | HRESULT_ALREADY_EMPTY => Ok(()),
        code => Err(FsError::new(
            ErrorCode::Io,
            format!(
                "Windows could not empty the Recycle Bin (0x{:08X})",
                code as u32
            ),
        )),
    }
}

#[cfg(test)]
mod tests;
