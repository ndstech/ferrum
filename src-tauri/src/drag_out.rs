//! FER-591: drag files out of Ferrum using a native Windows shell drag.
//!
//! A shell item array provides the file list (`CF_HDROP`) and shell formats for
//! selections spanning one or more folders. The drag runs on the OLE-initialised
//! main thread and offers copy only. IPC validates the source paths on disk.

use crate::domain::{ErrorCode, FsError};

/// Count rule: one or more paths, up to the file clipboard limit.
pub fn check_count(n: usize) -> Result<(), FsError> {
    if n == 0 {
        return Err(FsError::new(ErrorCode::InvalidPath, "Nothing to drag"));
    }
    if n > crate::clipboard_files::MAX_ITEMS {
        return Err(FsError::new(
            ErrorCode::InvalidPath,
            "Too many items to drag (the limit is 10,000)",
        ));
    }
    Ok(())
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::path::Path;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{IBindCtx, IDataObject};
    use windows::Win32::System::Ole::{DROPEFFECT_COPY, IDropSource};
    use windows::Win32::UI::Shell::{
        BHID_DataObject, Common::ITEMIDLIST, ILFree, SHCreateShellItemArrayFromIDLists,
        SHDoDragDrop, SHParseDisplayName,
    };
    use windows::core::{Error, PCWSTR};

    fn fail(operation: &str, error: Error) -> FsError {
        FsError::new(
            ErrorCode::Io,
            format!("{operation} failed (HRESULT {:#010x})", error.code().0),
        )
    }

    struct Pidl(*mut ITEMIDLIST);

    impl Pidl {
        fn parse(path: &str) -> Result<Self, FsError> {
            if Path::new(path)
                .parent()
                .is_none_or(|parent| parent.as_os_str().is_empty())
            {
                return Err(FsError::new(
                    ErrorCode::InvalidPath,
                    "A drive or share root cannot be dragged",
                )
                .with_path(path));
            }
            let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
            let mut pidl = Self(std::ptr::null_mut());
            // SAFETY: the null-terminated path and PIDL out pointer are valid for the call.
            unsafe {
                SHParseDisplayName(
                    PCWSTR(wide.as_ptr()),
                    None::<&IBindCtx>,
                    &mut pidl.0,
                    0,
                    None,
                )
            }
            .map_err(|error| fail("SHParseDisplayName", error).with_path(path))?;
            Ok(pidl)
        }
    }

    impl Drop for Pidl {
        fn drop(&mut self) {
            // SAFETY: the shell allocated each non-null PIDL, and this is its only owner.
            if !self.0.is_null() {
                unsafe { ILFree(Some(self.0)) };
            }
        }
    }

    fn data_object(paths: &[String]) -> Result<IDataObject, FsError> {
        let pidls = paths
            .iter()
            .map(|path| Pidl::parse(path))
            .collect::<Result<Vec<_>, _>>()?;
        let ids: Vec<_> = pidls.iter().map(|pidl| pidl.0.cast_const()).collect();
        // SAFETY: the absolute PIDLs are valid for the call, and the returned array owns its items.
        let items = unsafe { SHCreateShellItemArrayFromIDLists(&ids) }
            .map_err(|error| fail("SHCreateShellItemArrayFromIDLists", error))?;
        // SAFETY: BHID_DataObject requests the shell's IDataObject for these items.
        unsafe { items.BindToHandler(None::<&IBindCtx>, &BHID_DataObject) }
            .map_err(|error| fail("IShellItemArray::BindToHandler", error))
    }

    /// Must run on the main thread. Returns true when the target accepted a copy.
    pub fn run_drag(hwnd: isize, paths: &[String]) -> Result<bool, FsError> {
        let data = data_object(paths)?;
        // SAFETY: the window belongs to this OLE thread and data stays live throughout the drag.
        // Passing no drop source selects the shell's default source.
        let effect = unsafe {
            SHDoDragDrop(
                Some(HWND(hwnd as _)),
                &data,
                None::<&IDropSource>,
                DROPEFFECT_COPY,
            )
        }
        .map_err(|error| fail("SHDoDragDrop", error))?;
        Ok(effect.0 & DROPEFFECT_COPY.0 != 0)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
        use windows::Win32::System::Ole::{
            CF_HDROP, OleInitialize, OleUninitialize, ReleaseStgMedium,
        };
        use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

        #[test]
        fn exposes_all_selected_files_as_hdrop() {
            struct OleApartment;
            impl Drop for OleApartment {
                fn drop(&mut self) {
                    // SAFETY: balances OleInitialize on the same thread.
                    unsafe { OleUninitialize() };
                }
            }
            // SAFETY: initialise OLE on the test thread before accessing shell interfaces.
            unsafe { OleInitialize(None) }.unwrap();
            let _ole = OleApartment;
            let temp = tempfile::tempdir().unwrap();
            let other = temp.path().join("other");
            std::fs::create_dir(&other).unwrap();
            let paths = [
                temp.path().join("first.txt"),
                temp.path().join("second file.txt"),
                other.join("third.txt"),
            ]
            .map(|path| {
                std::fs::write(&path, "").unwrap();
                path.into_os_string().into_string().unwrap()
            });
            let format = FORMATETC {
                cfFormat: CF_HDROP.0,
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
                ..Default::default()
            };
            for selected in [&paths[..1], &paths[..2], &paths[..]] {
                let data = data_object(selected).unwrap();
                // SAFETY: the requested medium is an HGLOBAL owned by the caller on success.
                let mut medium = unsafe { data.GetData(&format) }.unwrap();
                assert_eq!(medium.tymed, TYMED_HGLOBAL.0 as u32);
                // SAFETY: the live CF_HDROP HGLOBAL contains the shell file list.
                let actual = unsafe {
                    let drop = HDROP(medium.u.hGlobal.0);
                    let count = DragQueryFileW(drop, u32::MAX, None);
                    let paths = (0..count)
                        .map(|index| {
                            let len = DragQueryFileW(drop, index, None) as usize;
                            let mut name = vec![0; len + 1];
                            DragQueryFileW(drop, index, Some(&mut name));
                            String::from_utf16_lossy(&name[..len])
                        })
                        .collect::<Vec<_>>();
                    ReleaseStgMedium(&mut medium);
                    paths
                };
                // The shell may expand an 8.3 TEMP path (CI: RUNNER~1), so compare real paths.
                let real = |p: &String| std::fs::canonicalize(p).unwrap();
                assert_eq!(
                    actual.iter().map(real).collect::<Vec<_>>(),
                    selected.iter().map(real).collect::<Vec<_>>()
                );
            }
        }
    }
}

#[cfg(windows)]
pub use native::run_drag;

#[cfg(not(windows))]
pub fn run_drag(_hwnd: isize, _paths: &[String]) -> Result<bool, FsError> {
    Err(FsError::new(
        ErrorCode::Unsupported,
        "Dragging files out requires Windows",
    ))
}

/// Shift currently held (used to turn an internal pane-to-pane drop into a move).
#[cfg(windows)]
pub fn shift_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    // SAFETY: GetAsyncKeyState has no preconditions; the high bit means down now.
    unsafe { GetAsyncKeyState(VK_SHIFT as i32) < 0 }
}

#[cfg(not(windows))]
pub fn shift_down() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_limits() {
        let max = crate::clipboard_files::MAX_ITEMS;
        assert!(check_count(0).is_err());
        assert!(check_count(1).is_ok());
        assert!(check_count(max).is_ok());
        assert!(check_count(max + 1).is_err());
    }
}
