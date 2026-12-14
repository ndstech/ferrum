//! FER-603: extra Places entries: OneDrive folders and installed WSL distros.
//!
//! Listing never touches `\\wsl.localhost` (that could boot the WSL VM): distros come from the
//! registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss`) only. Registry data is
//! untrusted, so every distro name is validated before it becomes part of a path. Opening an
//! entry goes through the normal async `list_dir` path (blocking IO on a worker thread).

use serde::Serialize;
use std::path::Path;

/// Longest distro name accepted (WSL itself limits names far below this).
const MAX_DISTRO_NAME: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Places {
    pub onedrive: Vec<Place>,
    pub wsl: Vec<Place>,
}

/// One `Lxss\{GUID}` subkey as read from the registry (values may be missing).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LxssEntry {
    pub distribution_name: Option<String>,
    pub state: Option<u32>,
}

/// Strict check for a name that is spliced into `\\wsl.localhost\<name>\`.
pub fn is_valid_distro_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_DISTRO_NAME
        && name != "."
        && name.trim() == name
        && !name.contains("..")
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
}

/// Pure: registry entries -> Places. Skips entries with `State` present and != 1 (installing /
/// uninstalling), invalid names and case-insensitive duplicates; sorted by name.
pub fn wsl_places_from_entries(entries: &[LxssEntry]) -> Vec<Place> {
    let mut names: Vec<&str> = Vec::new();
    for e in entries {
        if matches!(e.state, Some(s) if s != 1) {
            continue;
        }
        let Some(name) = e.distribution_name.as_deref() else {
            continue;
        };
        if !is_valid_distro_name(name) {
            continue;
        }
        if names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            continue;
        }
        names.push(name);
    }
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names
        .into_iter()
        .map(|n| Place {
            label: n.to_owned(),
            path: format!(r"\\wsl.localhost\{n}\"),
        })
        .collect()
}

fn norm_key(p: &str) -> String {
    p.trim().trim_end_matches(['\\', '/']).to_ascii_lowercase()
}

fn label_for(path: &str, business: bool) -> String {
    let leaf = path
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("");
    if let Some(org) = leaf.strip_prefix("OneDrive - ") {
        let org = org.trim();
        if !org.is_empty() && !org.chars().any(char::is_control) {
            return format!("OneDrive - {org}");
        }
    }
    if business {
        "OneDrive - Business".to_owned()
    } else {
        "OneDrive".to_owned()
    }
}

/// Pure (env and filesystem injected): personal from `OneDriveConsumer` / `OneDrive`, business
/// from `OneDriveCommercial`; existing directories only; the same path is listed once.
pub fn onedrive_places(
    env: impl Fn(&str) -> Option<String>,
    is_dir: impl Fn(&Path) -> bool,
) -> Vec<Place> {
    let get = |k: &str| env(k).filter(|v| !v.trim().is_empty());
    let candidates = [
        (get("OneDriveConsumer").or_else(|| get("OneDrive")), false),
        (get("OneDriveCommercial"), true),
    ];
    let mut out: Vec<Place> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (path, business) in candidates {
        let Some(path) = path else { continue };
        let path = path.trim().to_owned();
        if !Path::new(&path).is_absolute() || !is_dir(Path::new(&path)) {
            continue;
        }
        let key = norm_key(&path);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(Place {
            label: label_for(&path, business),
            path,
        });
    }
    out
}

#[cfg(windows)]
fn read_lxss_entries() -> Vec<LxssEntry> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_SZ, RegCloseKey, RegEnumKeyExW,
        RegOpenKeyExW, RegQueryValueExW,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let mut root: HKEY = std::ptr::null_mut();
    // SAFETY: NUL-terminated key name; `root` is a writable out parameter.
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Lxss").as_ptr(),
            0,
            KEY_READ,
            &mut root,
        )
    };
    if rc != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    // At most 64 distros: a hostile registry cannot make this loop long.
    for index in 0..64u32 {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        // SAFETY: `name` is writable for `len` UTF-16 units.
        let rc = unsafe {
            RegEnumKeyExW(
                root,
                index,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            break;
        }
        let sub = &name[..len as usize];
        let mut subkey: HKEY = std::ptr::null_mut();
        let mut sub_z: Vec<u16> = sub.to_vec();
        sub_z.push(0);
        // SAFETY: `root` is open; `sub_z` is NUL-terminated.
        if unsafe { RegOpenKeyExW(root, sub_z.as_ptr(), 0, KEY_READ, &mut subkey) } != 0 {
            continue;
        }
        let mut entry = LxssEntry::default();
        // DistributionName (REG_SZ).
        let mut buf = [0u16; 256];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let mut kind = 0u32;
        // SAFETY: `buf` is writable for `size` bytes.
        let rc = unsafe {
            RegQueryValueExW(
                subkey,
                wide("DistributionName").as_ptr(),
                std::ptr::null(),
                &mut kind,
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if rc == 0 && kind == REG_SZ {
            let units = (size as usize / 2).min(buf.len());
            let slice = &buf[..units];
            let end = slice.iter().position(|&c| c == 0).unwrap_or(units);
            entry.distribution_name = String::from_utf16(&slice[..end]).ok();
        }
        // State (REG_DWORD).
        let mut state = 0u32;
        let mut ssize = 4u32;
        let mut skind = 0u32;
        // SAFETY: `state` is writable for 4 bytes.
        let rc = unsafe {
            RegQueryValueExW(
                subkey,
                wide("State").as_ptr(),
                std::ptr::null(),
                &mut skind,
                (&mut state as *mut u32).cast(),
                &mut ssize,
            )
        };
        if rc == 0 && skind == REG_DWORD {
            entry.state = Some(state);
        }
        // SAFETY: closing the key opened above.
        unsafe { RegCloseKey(subkey) };
        out.push(entry);
    }
    // SAFETY: closing the key opened above.
    unsafe { RegCloseKey(root) };
    out
}

#[cfg(not(windows))]
fn read_lxss_entries() -> Vec<LxssEntry> {
    Vec::new()
}

/// Blocking: reads env, checks the OneDrive folders exist and reads the WSL registry list.
pub fn list_places() -> Places {
    Places {
        onedrive: onedrive_places(|k| std::env::var(k).ok(), |p| p.is_dir()),
        wsl: wsl_places_from_entries(&read_lxss_entries()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: Option<&str>, state: Option<u32>) -> LxssEntry {
        LxssEntry {
            distribution_name: name.map(str::to_owned),
            state,
        }
    }

    #[test]
    fn valid_distros_become_wsl_localhost_paths_sorted() {
        let got = wsl_places_from_entries(&[
            e(Some("Ubuntu-22.04"), Some(1)),
            e(Some("Debian"), None),
            e(Some("docker-desktop"), Some(1)),
        ]);
        let labels: Vec<_> = got.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["Debian", "docker-desktop", "Ubuntu-22.04"]);
        assert_eq!(got[2].path, r"\\wsl.localhost\Ubuntu-22.04\");
    }

    #[test]
    fn invalid_names_are_rejected() {
        let long = "a".repeat(65);
        let bad = [
            "",
            " ",
            "a\\b",
            "a/b",
            "..",
            "a..b",
            ".",
            "Ubu\x07ntu",
            "Ubu\nntu",
            "x:y",
            "a*b",
            " Ubuntu",
            "Ubuntu ",
            long.as_str(),
        ];
        for name in bad {
            assert!(!is_valid_distro_name(name), "{name:?} must be rejected");
            assert!(wsl_places_from_entries(&[e(Some(name), Some(1))]).is_empty());
        }
        assert!(is_valid_distro_name("Ubuntu"));
        assert!(is_valid_distro_name("Ubuntu-24.04"));
        assert!(is_valid_distro_name("kali linux"));
    }

    #[test]
    fn state_not_one_missing_name_and_duplicates_are_skipped() {
        let got = wsl_places_from_entries(&[
            e(Some("Installing"), Some(3)),
            e(None, Some(1)),
            e(Some("Ubuntu"), Some(1)),
            e(Some("ubuntu"), Some(1)),
        ]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].label, "Ubuntu");
        assert!(wsl_places_from_entries(&[]).is_empty());
    }

    fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn onedrive_personal_and_business_with_org_label() {
        let got = onedrive_places(
            env_of(&[
                ("OneDrive", r"C:\Users\a\OneDrive"),
                ("OneDriveCommercial", r"C:\Users\a\OneDrive - Contoso Ltd"),
            ]),
            |_| true,
        );
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].label, "OneDrive");
        assert_eq!(got[1].label, "OneDrive - Contoso Ltd");
        assert_eq!(got[1].path, r"C:\Users\a\OneDrive - Contoso Ltd");
    }

    #[test]
    fn onedrive_same_path_is_deduped_and_consumer_wins() {
        let got = onedrive_places(
            env_of(&[
                ("OneDrive", r"C:\Users\a\OneDrive - Contoso"),
                ("OneDriveCommercial", r"c:\users\a\onedrive - contoso\"),
            ]),
            |_| true,
        );
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].label, "OneDrive - Contoso");
        let got = onedrive_places(
            env_of(&[
                ("OneDriveConsumer", r"C:\Users\a\OneDrive"),
                ("OneDrive", r"C:\Elsewhere"),
            ]),
            |_| true,
        );
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, r"C:\Users\a\OneDrive");
    }

    #[test]
    fn onedrive_missing_dirs_empty_and_relative_values_are_ignored() {
        let none = onedrive_places(env_of(&[("OneDrive", r"C:\gone")]), |_| false);
        assert!(none.is_empty());
        assert!(onedrive_places(env_of(&[]), |_| true).is_empty());
        assert!(onedrive_places(env_of(&[("OneDrive", "  ")]), |_| true).is_empty());
        assert!(onedrive_places(env_of(&[("OneDrive", "relative\\x")]), |_| true).is_empty());
        let biz = onedrive_places(env_of(&[("OneDriveCommercial", r"D:\Work")]), |_| true);
        assert_eq!(biz[0].label, "OneDrive - Business");
    }
}
