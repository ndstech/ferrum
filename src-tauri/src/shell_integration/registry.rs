//! FER-604: Ferrum as the default folder handler, per user, opt in, fully reversible.
//!
//! Only `Directory` and `Drive` get a new default verb (tested 2026-12-15 on Windows 11 26300):
//! both `ShellExecute` on a folder and `SHOpenFolderAndSelectItems` ("Show in folder") start that
//! verb with the folder in `%1`, while virtual folders (Control Panel, Home, Recycle Bin) still
//! belong to `Folder` and keep opening in Explorer. Nothing under HKLM is touched.
//!
//! Written (HKCU\Software\Classes):
//! - `<Class>\shell\Ferrum.Open` = "Open in Ferrum", `command` = `"<ferrum.exe>" --open "%1"`
//! - `<Class>\shell` (default) = `Ferrum.Open`; the previous value is kept in
//!   `HKCU\Software\Ferrum\ShellIntegration\Prev<Class>` and put back on disable.
//!
//! The NSIS uninstaller undoes the same keys (`windows/installer-hooks.nsh`, FER604 macros), so an
//! uninstall never leaves folders pointing at a missing exe.

pub const VERB: &str = "Ferrum.Open";
pub const CLASSES: [&str; 2] = ["Directory", "Drive"];
pub const BACKUP_KEY: &str = r"Software\Ferrum\ShellIntegration";

/// The command line written for the verb. Pure for testability.
pub fn command_line(exe: &str) -> String {
    format!("\"{exe}\" --open \"%1\"")
}

/// Is a verb command ours and pointing at `exe`? Case-insensitive on the exe path.
pub fn command_matches(found: &str, exe: &str) -> bool {
    found.eq_ignore_ascii_case(&command_line(exe))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    /// Explorer opens folders (none of our keys is the default).
    Off,
    /// Ferrum is the default for every class and the command points at this exe.
    On,
    /// Ours in part, or pointing at another exe (an older install, a dev build).
    Partial,
}

#[cfg(windows)]
mod imp {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW,
        RegSetValueExW,
    };
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn err(code: u32, what: &str) -> String {
        format!("{what}: {}", std::io::Error::from_raw_os_error(code as i32))
    }

    /// A REG_SZ value under HKCU; `Ok(None)` when the key or value does not exist.
    pub fn get(key: &str, name: &str) -> Result<Option<String>, String> {
        let k = wide(key);
        let n = wide(name);
        let mut len: u32 = 0;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                n.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut len,
            )
        };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if rc != ERROR_SUCCESS {
            return Err(err(rc, key));
        }
        if len as usize > 2 * (super::super::target::MAX_PATH_CHARS + 64) {
            return Err(format!("{key}: value too long"));
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2) + 1];
        let mut len2 = (buf.len() * 2) as u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                n.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len2,
            )
        };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if rc != ERROR_SUCCESS {
            return Err(err(rc, key));
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Ok(Some(String::from_utf16_lossy(&buf[..end])))
    }

    pub fn set(key: &str, name: &str, value: &str) -> Result<(), String> {
        let k = wide(key);
        let mut h: HKEY = std::ptr::null_mut();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut h,
                std::ptr::null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(err(rc, key));
        }
        let n = wide(name);
        let v = wide(value);
        let rc = unsafe {
            RegSetValueExW(
                h,
                n.as_ptr(),
                0,
                REG_SZ,
                v.as_ptr().cast(),
                (v.len() * 2) as u32,
            )
        };
        unsafe { RegCloseKey(h) };
        if rc != ERROR_SUCCESS {
            return Err(err(rc, key));
        }
        Ok(())
    }

    pub fn delete_value(key: &str, name: &str) -> Result<(), String> {
        let k = wide(key);
        let n = wide(name);
        let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr()) };
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            return Err(err(rc, key));
        }
        Ok(())
    }

    pub fn delete_tree(key: &str) -> Result<(), String> {
        let k = wide(key);
        let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            return Err(err(rc, key));
        }
        // RegDeleteTreeW empties the key; remove the key itself too.
        let rc = unsafe {
            windows_sys::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, k.as_ptr())
        };
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            return Err(err(rc, key));
        }
        Ok(())
    }

    pub fn notify_assoc_changed() {
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED as i32,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
    }
}

#[cfg(windows)]
fn shell_key(class: &str) -> String {
    format!(r"Software\Classes\{class}\shell")
}

#[cfg(windows)]
fn exe_path() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("exe: {e}"))?;
    let s = exe.to_string_lossy().into_owned();
    // A verbatim prefix would not run from the shell; current_exe never returns one, but be sure.
    Ok(s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s))
}

#[cfg(windows)]
pub fn status() -> Status {
    let Ok(exe) = exe_path() else {
        return Status::Off;
    };
    let mut ours = 0;
    let mut exact = 0;
    for class in CLASSES {
        let key = shell_key(class);
        if imp::get(&key, "").ok().flatten().as_deref() == Some(VERB) {
            ours += 1;
            let cmd = imp::get(&format!(r"{key}\{VERB}\command"), "")
                .ok()
                .flatten();
            if cmd.is_some_and(|c| command_matches(&c, &exe)) {
                exact += 1;
            }
        }
    }
    match (ours, exact) {
        (0, _) => Status::Off,
        (o, e) if o == CLASSES.len() && e == CLASSES.len() => Status::On,
        _ => Status::Partial,
    }
}

/// Makes Ferrum the folder handler for this user. Idempotent; also repairs a Partial state.
#[cfg(windows)]
pub fn enable() -> Result<(), String> {
    let exe = exe_path()?;
    for class in CLASSES {
        let key = shell_key(class);
        let verb = format!(r"{key}\{VERB}");
        imp::set(&verb, "", "Open in Ferrum")?;
        imp::set(&verb, "Icon", &format!("\"{exe}\",0"))?;
        imp::set(&format!(r"{verb}\command"), "", &command_line(&exe))?;
        let current = imp::get(&key, "")?;
        if current.as_deref() != Some(VERB) {
            // Remember what was there so disable (and the uninstaller) can put it back.
            match current.filter(|v| !v.is_empty()) {
                Some(prev) => imp::set(BACKUP_KEY, &format!("Prev{class}"), &prev)?,
                None => imp::delete_value(BACKUP_KEY, &format!("Prev{class}"))?,
            }
            imp::set(&key, "", VERB)?;
        }
    }
    imp::notify_assoc_changed();
    Ok(())
}

/// Gives folders back to Explorer. Safe to call when nothing was enabled.
#[cfg(windows)]
pub fn disable() -> Result<(), String> {
    let mut first_err = None;
    for class in CLASSES {
        let key = shell_key(class);
        let backup_name = format!("Prev{class}");
        let r = (|| {
            if imp::get(&key, "")?.as_deref() == Some(VERB) {
                match imp::get(BACKUP_KEY, &backup_name)?.filter(|v| v != VERB && !v.is_empty()) {
                    Some(prev) => imp::set(&key, "", &prev)?,
                    None => imp::delete_value(&key, "")?,
                }
            }
            imp::delete_tree(&format!(r"{key}\{VERB}"))?;
            imp::delete_value(BACKUP_KEY, &backup_name)
        })();
        if let Err(e) = r {
            first_err.get_or_insert(e);
        }
    }
    imp::notify_assoc_changed();
    first_err.map_or(Ok(()), Err)
}

#[cfg(not(windows))]
pub fn status() -> Status {
    Status::Off
}
#[cfg(not(windows))]
pub fn enable() -> Result<(), String> {
    Err("Windows only".into())
}
#[cfg(not(windows))]
pub fn disable() -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the user's real HKCU, so it only runs on request:
    /// `cargo test --lib real_registry_round_trip -- --ignored`. Needs the setting off first.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn real_registry_round_trip() {
        assert_eq!(
            status(),
            Status::Off,
            "turn the setting off before this test"
        );
        let before: Vec<_> = CLASSES
            .iter()
            .map(|c| imp::get(&shell_key(c), "").unwrap())
            .collect();
        enable().unwrap();
        assert_eq!(status(), Status::On);
        enable().unwrap(); // idempotent: the backup must still be the original value
        disable().unwrap();
        assert_eq!(status(), Status::Off);
        let after: Vec<_> = CLASSES
            .iter()
            .map(|c| imp::get(&shell_key(c), "").unwrap())
            .collect();
        assert_eq!(before, after);
        for c in CLASSES {
            assert_eq!(
                imp::get(&format!(r"{}\{VERB}\command", shell_key(c)), "").unwrap(),
                None
            );
            assert_eq!(imp::get(BACKUP_KEY, &format!("Prev{c}")).unwrap(), None);
        }
    }

    #[test]
    fn command_line_quotes_exe_and_argument() {
        assert_eq!(
            command_line(r"C:\Program Files\Ferrum\ferrum.exe"),
            r#""C:\Program Files\Ferrum\ferrum.exe" --open "%1""#
        );
        assert!(command_matches(
            r#""c:\program files\ferrum\FERRUM.exe" --open "%1""#,
            r"C:\Program Files\Ferrum\ferrum.exe"
        ));
        assert!(!command_matches(
            r#""C:\other\ferrum.exe" --open "%1""#,
            r"C:\Program Files\Ferrum\ferrum.exe"
        ));
    }
}
