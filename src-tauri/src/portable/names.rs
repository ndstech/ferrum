//! Object names come from the device and are untrusted. Nothing of a device name becomes a path
//! component without [`sanitise`], and two objects of one folder never get the same name
//! ([`unique`]).

use super::MAX_NAME_UNITS;
use std::collections::HashSet;

/// Raw characters looked at; anything after is dropped before any other work.
const MAX_RAW_CHARS: usize = 1024;

/// Direction overrides, zero-width and other invisible characters that hide or reorder text.
pub fn is_hidden_char(c: char) -> bool {
    c.is_control() || crate::hotlist::model::is_format_char(c)
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The longest prefix of `s` with at most `max` UTF-16 units.
fn prefix_units(s: &str, max: usize) -> &str {
    let mut used = 0;
    for (at, c) in s.char_indices() {
        used += c.len_utf16();
        if used > max {
            return &s[..at];
        }
    }
    s
}

/// `(stem, ".ext")`; the extension is empty for dotfiles, extensionless names and absurdly long
/// "extensions".
fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && units(&name[at..]) <= 32 => name.split_at(at),
        _ => (name, ""),
    }
}

/// Keep the extension while cutting to `max` units.
fn shorten(name: &str, max: usize) -> String {
    if units(name) <= max {
        return name.to_string();
    }
    let (stem, ext) = split_extension(name);
    format!("{}{ext}", prefix_units(stem, max - units(ext)))
}

/// One legal Windows file name: no separators, no `:` (alternate data streams), no wildcard or
/// control characters, no `.`/`..`, no trailing dots or spaces, no reserved device name, at most
/// [`MAX_NAME_UNITS`] UTF-16 units. Never empty.
pub fn sanitise(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .take(MAX_RAW_CHARS)
        .map(|c| {
            if is_hidden_char(c) || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let short = shorten(cleaned.trim_end_matches(['.', ' ']), MAX_NAME_UNITS);
    let name = short.trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return "_".to_string();
    }
    if crate::path_guard::is_reserved_device_name(name) {
        return format!("_{}", prefix_units(name, MAX_NAME_UNITS - 1));
    }
    name.to_string()
}

/// Case-insensitive identity of a name, as NTFS sees it.
pub fn key(name: &str) -> String {
    crate::copy_native::upper_invariant(name)
}

/// `name (n).ext`, the spelling the copy engine uses for "Keep both".
pub fn numbered(name: &str, n: u32) -> String {
    let (stem, ext) = split_extension(name);
    let suffix = format!(" ({n}){ext}");
    format!(
        "{}{suffix}",
        prefix_units(stem, MAX_NAME_UNITS.saturating_sub(units(&suffix)))
    )
}

/// `name`, or its first free numbered form; records the result in `taken` (keys).
pub fn unique(name: &str, taken: &mut HashSet<String>) -> String {
    if taken.insert(key(name)) {
        return name.to_string();
    }
    for n in 2.. {
        let candidate = numbered(name, n);
        if taken.insert(key(&candidate)) {
            return candidate;
        }
    }
    unreachable!("a folder holds fewer than u32::MAX entries")
}
