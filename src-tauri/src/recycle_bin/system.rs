//! The real machine: the bins of the current user and the shell calls.

use super::{BinRoot, BinShell};
use std::path::Path;

/// The current user's bin on every local fixed or removable drive. The SID comes from the process
/// token.
#[cfg(windows)]
pub fn system_roots() -> std::io::Result<Vec<BinRoot>> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const DRIVE_REMOVABLE: u32 = 2;

    let sid = crate::fast_scan::current_user_sid()?;
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    Ok((0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let root = format!("{}:\\", char::from(b'A' + i));
            let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
            // SAFETY: NUL-terminated root.
            let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
            (kind == crate::recycle_gate::DRIVE_FIXED || kind == DRIVE_REMOVABLE)
                .then(|| BinRoot::new(root, &sid))
                .flatten()
        })
        .collect())
}

#[cfg(not(windows))]
pub fn system_roots() -> std::io::Result<Vec<BinRoot>> {
    Ok(Vec::new())
}

pub struct SystemShell;

impl BinShell for SystemShell {
    #[cfg(windows)]
    fn empty_all(&self) -> i32 {
        use windows_sys::Win32::UI::Shell::{SHERB_NOCONFIRMATION, SHEmptyRecycleBinW};
        // SAFETY: no owner window and a null root (all drives) are documented values.
        unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), SHERB_NOCONFIRMATION) }
    }

    #[cfg(not(windows))]
    fn empty_all(&self) -> i32 {
        -1
    }

    #[cfg(windows)]
    fn changed(&self, dir: &Path) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::{SHCNE_UPDATEDIR, SHCNF_PATHW, SHChangeNotify};
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated path that outlives the call, matching SHCNF_PATHW.
        unsafe {
            SHChangeNotify(
                SHCNE_UPDATEDIR as i32,
                SHCNF_PATHW,
                wide.as_ptr().cast(),
                std::ptr::null(),
            )
        }
    }

    #[cfg(not(windows))]
    fn changed(&self, _dir: &Path) {}
}
