//! The `mtp:\\<device>\<storage>\<folder>\...` location format (FER-605).
//!
//! `<device>` is the short token the backend assigned to a connected device; the other segments
//! are the unique, sanitised names of a listing. An `mtp:` string is never a filesystem path:
//! only the `portable_*` commands accept it, `domain::validate_path` refuses it for everything
//! else and [`super::guard`] refuses it at the IPC boundary.

use super::{MAX_DEPTH, MAX_NAME_UNITS};

pub const PREFIX: &str = r"mtp:\\";

/// A string that is (or claims to be) a device location, in any spelling.
pub fn is_portable(path: &str) -> bool {
    path.trim_start()
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("mtp:"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub device: String,
    /// Below the device: storage first, then folders. Empty = the device itself.
    pub segments: Vec<String>,
}

/// Strict parser. One trailing separator is tolerated (the UI's "parent folder" keeps it).
pub fn parse(path: &str) -> Option<Location> {
    let rest = path.strip_prefix(PREFIX)?;
    let rest = rest.strip_suffix('\\').unwrap_or(rest);
    let mut parts = rest.split('\\');
    let device = parts.next()?;
    if device.is_empty() || device.len() > 32 || !device.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return None;
    }
    let mut segments = Vec::new();
    for part in parts {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.contains('/')
            || part.chars().any(char::is_control)
            || part.encode_utf16().count() > MAX_NAME_UNITS
            || segments.len() >= MAX_DEPTH
        {
            return None;
        }
        segments.push(part.to_string());
    }
    Some(Location {
        device: device.to_string(),
        segments,
    })
}

pub fn root_of(device: &str) -> String {
    format!("{PREFIX}{device}")
}

pub fn join(parent: &str, name: &str) -> String {
    format!("{}\\{name}", parent.trim_end_matches('\\'))
}
