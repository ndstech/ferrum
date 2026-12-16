//! FER-604: makes Ferrum's window findable as a shell window, so `SHOpenFolderAndSelectItems`
//! ("Show in folder" in browsers, chat apps, ...) selects the file in Ferrum.
//!
//! Adapted from WinRust `plugins/rust-explorer/src/shellwin.rs` (MIT OR Apache-2.0, the same
//! licence as Ferrum). The shell looks a folder up in `IShellWindows`, asks the window for its
//! `Document`, then the folder-view service, and calls `IShellView::SelectItem`. Everything else it
//! might ask answers "not implemented".
//!
//! Only a window registered when the caller asks is found; when there is none, Windows starts the
//! folder's handler (our `--open` verb) and gives up selecting after 20 s. So, while Ferrum is the
//! folder handler, it registers:
//! - the folders its panes show ("live" entries, updated as the panes navigate), and
//! - stand-ins for common folders (Downloads, Desktop, Documents, Pictures, Videos, Music).
//!
//! Each folder is registered twice: under the canonical ID list and under the one the desktop
//! folder parses from a path with a trailing separator (Chromium's spelling, which can differ).
//!
//! Threading: everything here runs on the main (UI, STA) thread; the shell calls back on it
//! through COM. `SelectItem` only queues a path for the frontend ([`set_sink`]); it never runs,
//! opens or changes anything.

use std::cell::RefCell;
use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Variant::*;
use windows::Win32::UI::Controls::{LPFNSVADDPROPSHEETPAGE, TBBUTTON};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{HMENU, MSG};
use windows::core::*;

use super::target::dir_key;

type Sink = Box<dyn Fn(PathBuf) + Send + Sync>;
static SINK: OnceLock<Sink> = OnceLock::new();

/// Where `SelectItem` sends the file the shell wants selected (set once at startup).
pub fn set_sink(sink: Sink) {
    let _ = SINK.set(sink);
}

struct Reg {
    sw: IShellWindows,
    cookie: i32,
}

/// A change to apply. Changes run one at a time; see [`drive`].
enum Op {
    Start(isize, Vec<PathBuf>),
    Live(Vec<String>),
    Stop,
}

#[derive(Default)]
struct State {
    hwnd: isize,
    /// (folder key, registrations) for the folders the panes show.
    live: Vec<(String, Vec<Reg>)>,
    resident: Vec<Reg>,
    /// The folders the panes reported last, also while off (registered on start).
    last_live: Vec<String>,
    /// A change is being applied; new ones wait in `queued`.
    busy: bool,
    queued: Vec<Op>,
}

thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }

fn nope<T>() -> Result<T> {
    Err(E_NOTIMPL.into())
}
fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}
fn url(dir: &str) -> String {
    format!("file:///{}", dir.replace('\\', "/"))
}

fn pidl_variant(dir: &Path, desktop_pidl: bool) -> Option<VARIANT> {
    unsafe {
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        if desktop_pidl {
            let mut path = dir.to_path_buf();
            path.push("");
            let mut name = wide(path.as_os_str());
            SHGetDesktopFolder()
                .ok()?
                .ParseDisplayName(
                    HWND::default(),
                    None::<&IBindCtx>,
                    PWSTR(name.as_mut_ptr()),
                    None,
                    &mut pidl,
                    std::ptr::null_mut(),
                )
                .ok()?;
        } else {
            let name = wide(dir.as_os_str());
            SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut pidl, 0, None).ok()?;
        }
        if pidl.is_null() {
            return None;
        }
        let variant = InitVariantFromBuffer(pidl as *const c_void, ILGetSize(Some(pidl))).ok();
        CoTaskMemFree(Some(pidl as *const c_void));
        variant
    }
}

fn register_one(hwnd: isize, dir: &Path) -> Vec<Reg> {
    let mut out = Vec::new();
    for desktop_pidl in [false, true] {
        let r = (|| -> Result<Reg> {
            let location = pidl_variant(dir, desktop_pidl).ok_or(Error::from(E_INVALIDARG))?;
            unsafe {
                let sw: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
                let me: IWebBrowser2 = Browser {
                    hwnd,
                    dir: dir.to_string_lossy().into_owned(),
                }
                .into();
                let cookie = sw.Register(&me.cast::<IDispatch>()?, hwnd as i32, SWC_BROWSER)?;
                if let Err(e) = sw.OnNavigate(cookie, &location) {
                    let _ = sw.Revoke(cookie);
                    return Err(e);
                }
                Ok(Reg { sw, cookie })
            }
        })();
        match r {
            Ok(reg) => out.push(reg),
            Err(e) => log::debug!("shell window {}: {e}", dir.display()),
        }
    }
    out
}

fn revoke(regs: Vec<Reg>) {
    for r in regs {
        unsafe {
            let _ = r.sw.Revoke(r.cookie);
        }
    }
}

/// Starts answering the shell for `hwnd`: stand-ins for `resident` folders, plus the folders
/// the panes reported. Main thread only.
pub fn start(hwnd: isize, resident: Vec<PathBuf>) {
    submit(Op::Start(hwnd, resident));
}

/// The panes now show `dirs`: registers new folders, revokes those no longer shown.
/// Remembered while off. Main thread only.
pub fn set_live(dirs: Vec<String>) {
    STATE.with_borrow_mut(|s| s.last_live = dirs.clone());
    submit(Op::Live(dirs));
}

/// Revokes everything (shell integration turned off, or exit). Main thread only.
pub fn stop() {
    submit(Op::Stop);
}

/// Queues `op`, or applies it now when nothing else is running.
///
/// The COM calls below go to explorer.exe; an outgoing call from this STA thread pumps messages,
/// so another `run_on_main_thread` task (the next navigation) can run in the middle of it. No
/// `RefCell` borrow is held across those calls: a change that arrives meanwhile is queued and
/// applied by the loop that is already running (only the newest `Live` is kept).
fn submit(op: Op) {
    let run_now = STATE.with_borrow_mut(|s| {
        if s.busy {
            if matches!(op, Op::Live(_)) {
                s.queued.retain(|q| !matches!(q, Op::Live(_)));
            }
            s.queued.push(op);
            None
        } else {
            s.busy = true;
            Some(op)
        }
    });
    if let Some(op) = run_now {
        drive(op);
    }
}

fn drive(first: Op) {
    let mut next = Some(first);
    while let Some(op) = next {
        apply(op);
        next = STATE.with_borrow_mut(|s| {
            if s.queued.is_empty() {
                s.busy = false;
                None
            } else {
                Some(s.queued.remove(0))
            }
        });
    }
}

fn apply(op: Op) {
    match op {
        Op::Start(hwnd, resident) => {
            if STATE.with_borrow(|s| s.hwnd != 0) {
                return;
            }
            let mut regs = Vec::new();
            for dir in &resident {
                regs.extend(register_one(hwnd, dir));
            }
            let live = STATE.with_borrow_mut(|s| {
                s.hwnd = hwnd;
                s.resident = regs;
                s.last_live.clone()
            });
            apply(Op::Live(live));
        }
        Op::Live(dirs) => {
            let (hwnd, old) = STATE.with_borrow_mut(|s| (s.hwnd, std::mem::take(&mut s.live)));
            if hwnd == 0 {
                return;
            }
            let wanted: Vec<(String, &String)> = dirs.iter().map(|d| (dir_key(d), d)).collect();
            let mut kept = Vec::new();
            for (key, regs) in old {
                if wanted.iter().any(|(k, _)| *k == key) {
                    kept.push((key, regs));
                } else {
                    revoke(regs);
                }
            }
            for (key, dir) in wanted {
                if !kept.iter().any(|(k, _)| *k == key) {
                    let regs = register_one(hwnd, Path::new(dir));
                    kept.push((key, regs));
                }
            }
            STATE.with_borrow_mut(|s| s.live = kept);
        }
        Op::Stop => {
            let (live, resident) = STATE.with_borrow_mut(|s| {
                s.hwnd = 0;
                (std::mem::take(&mut s.live), std::mem::take(&mut s.resident))
            });
            for (_, regs) in live {
                revoke(regs);
            }
            revoke(resident);
        }
    }
}

#[implement(IWebBrowser2, IServiceProvider)]
struct Browser {
    hwnd: isize,
    dir: String,
}
impl IServiceProvider_Impl for Browser_Impl {
    fn QueryService(
        &self,
        _svc: *const GUID,
        riid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if riid.is_null() || out.is_null() {
            return Err(E_POINTER.into());
        }
        if unsafe { *riid == IShellBrowser::IID } {
            let sb: IShellBrowser = ShellBrowser {
                hwnd: self.hwnd,
                dir: self.dir.clone(),
            }
            .into();
            return unsafe { sb.query(&*riid, out).ok() };
        }
        let v: IShellView = View {
            hwnd: self.hwnd,
            dir: self.dir.clone(),
        }
        .into();
        unsafe { v.query(&*riid, out).ok() }
    }
}
impl IDispatch_Impl for Browser_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        nope()
    }
    fn GetIDsOfNames(
        &self,
        _: *const GUID,
        _: *const PCWSTR,
        _: u32,
        _: u32,
        _: *mut i32,
    ) -> Result<()> {
        nope()
    }
    fn Invoke(
        &self,
        _: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        _: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        nope()
    }
}

#[implement(IShellBrowser)]
struct ShellBrowser {
    hwnd: isize,
    dir: String,
}
impl IOleWindow_Impl for ShellBrowser_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(HWND(self.hwnd as *mut c_void))
    }
    fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}
impl IShellBrowser_Impl for ShellBrowser_Impl {
    fn InsertMenusSB(&self, _: HMENU, _: *mut OLEMENUGROUPWIDTHS) -> Result<()> {
        nope()
    }
    fn SetMenuSB(&self, _: HMENU, _: isize, _: HWND) -> Result<()> {
        Ok(())
    }
    fn RemoveMenusSB(&self, _: HMENU) -> Result<()> {
        Ok(())
    }
    fn SetStatusTextSB(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn EnableModelessSB(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn TranslateAcceleratorSB(&self, _: *const MSG, _: u16) -> Result<()> {
        nope()
    }
    fn BrowseObject(&self, _: *const ITEMIDLIST, _: u32) -> Result<()> {
        nope()
    }
    fn GetViewStateStream(&self, _: u32) -> Result<IStream> {
        nope()
    }
    fn GetControlWindow(&self, _: u32) -> Result<HWND> {
        nope()
    }
    fn SendControlMsg(&self, _: u32, _: u32, _: WPARAM, _: LPARAM, _: *mut LRESULT) -> Result<()> {
        nope()
    }
    fn QueryActiveShellView(&self) -> Result<IShellView> {
        Ok(View {
            hwnd: self.hwnd,
            dir: self.dir.clone(),
        }
        .into())
    }
    fn OnViewWindowActive(&self, _: Ref<'_, IShellView>) -> Result<()> {
        Ok(())
    }
    fn SetToolbarItems(&self, _: *const TBBUTTON, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
}

/// What `Document` returns: only the folder-view service is answered.
#[implement(IDispatch, IServiceProvider)]
struct Doc {
    hwnd: isize,
    dir: String,
}
impl IDispatch_Impl for Doc_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
        nope()
    }
    fn GetIDsOfNames(
        &self,
        _: *const GUID,
        _: *const PCWSTR,
        _: u32,
        _: u32,
        _: *mut i32,
    ) -> Result<()> {
        nope()
    }
    fn Invoke(
        &self,
        _: i32,
        _: *const GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        _: *const DISPPARAMS,
        _: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> Result<()> {
        nope()
    }
}
impl IServiceProvider_Impl for Doc_Impl {
    fn QueryService(
        &self,
        _svc: *const GUID,
        riid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if riid.is_null() || out.is_null() {
            return Err(E_POINTER.into());
        }
        let v: IShellView = View {
            hwnd: self.hwnd,
            dir: self.dir.clone(),
        }
        .into();
        unsafe { v.query(&*riid, out).ok() }
    }
}

#[implement(IShellView)]
struct View {
    hwnd: isize,
    dir: String,
}
impl IOleWindow_Impl for View_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(HWND(self.hwnd as *mut c_void))
    }
    fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}
impl IShellView_Impl for View_Impl {
    fn TranslateAccelerator(&self, _: *const MSG) -> HRESULT {
        E_NOTIMPL
    }
    fn EnableModeless(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn UIActivate(&self, _: u32) -> Result<()> {
        Ok(())
    }
    fn Refresh(&self) -> Result<()> {
        Ok(())
    }
    fn CreateViewWindow(
        &self,
        _: Ref<IShellView>,
        _: *const FOLDERSETTINGS,
        _: Ref<IShellBrowser>,
        _: *const RECT,
    ) -> Result<HWND> {
        nope()
    }
    fn DestroyViewWindow(&self) -> Result<()> {
        Ok(())
    }
    fn GetCurrentInfo(&self) -> Result<FOLDERSETTINGS> {
        nope()
    }
    fn AddPropertySheetPages(&self, _: u32, _: LPFNSVADDPROPSHEETPAGE, _: LPARAM) -> Result<()> {
        nope()
    }
    fn SaveViewState(&self) -> Result<()> {
        Ok(())
    }
    fn SelectItem(&self, pidl: *const ITEMIDLIST, flags: u32) -> Result<()> {
        if pidl.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // Deselect calls (SVSI_DESELECT = 0, SVSI_DESELECTOTHERS alone) carry nothing to show.
        if flags & (SVSI_SELECT.0 as u32 | SVSI_FOCUSED.0 as u32) == 0 {
            return Ok(());
        }
        let path = item_path(pidl, &self.dir).ok_or(Error::from(E_FAIL))?;
        if let Some(sink) = SINK.get() {
            sink(path);
        }
        Ok(())
    }
    fn GetItemObject(&self, _: &_SVGIO, _: *const GUID, _: *mut *mut c_void) -> Result<()> {
        nope()
    }
}

/// The file-system path of the item the shell sent: relative to the folder (or absolute).
fn item_path(pidl: *const ITEMIDLIST, dir: &str) -> Option<PathBuf> {
    let name = |p: *const ITEMIDLIST| unsafe {
        let s = SHGetNameFromIDList(p, SIGDN_FILESYSPATH).ok()?;
        let r = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as *const c_void));
        r.map(PathBuf::from)
    };
    let key = dir_key(dir);
    let in_dir = |p: &Path| {
        p.parent()
            .is_some_and(|d| dir_key(&d.to_string_lossy()) == key)
    };
    if let Some(abs) = name(pidl)
        && in_dir(&abs)
    {
        return Some(abs);
    }
    let w = wide(std::ffi::OsStr::new(dir));
    let joined = unsafe {
        let mut base: *mut ITEMIDLIST = std::ptr::null_mut();
        SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut base, 0, None)
            .ok()
            .and_then(|_| {
                let abs = ILCombine(Some(base), Some(pidl));
                let p = if abs.is_null() { None } else { name(abs) };
                if !abs.is_null() {
                    ILFree(Some(abs));
                }
                CoTaskMemFree(Some(base as *const c_void));
                p
            })
    };
    joined
        .filter(|p| in_dir(p) || p.exists())
        .or_else(|| name(pidl))
}

// The rest of the browser interface: nothing to offer.
impl IWebBrowser_Impl for Browser_Impl {
    fn GoBack(&self) -> Result<()> {
        nope()
    }
    fn GoForward(&self) -> Result<()> {
        nope()
    }
    fn GoHome(&self) -> Result<()> {
        nope()
    }
    fn GoSearch(&self) -> Result<()> {
        nope()
    }
    fn Navigate(
        &self,
        _: &BSTR,
        _: *const VARIANT,
        _: *const VARIANT,
        _: *const VARIANT,
        _: *const VARIANT,
    ) -> Result<()> {
        nope()
    }
    fn Refresh(&self) -> Result<()> {
        nope()
    }
    fn Refresh2(&self, _: *const VARIANT) -> Result<()> {
        nope()
    }
    fn Stop(&self) -> Result<()> {
        nope()
    }
    fn Application(&self) -> Result<IDispatch> {
        nope()
    }
    fn Parent(&self) -> Result<IDispatch> {
        nope()
    }
    fn Container(&self) -> Result<IDispatch> {
        nope()
    }
    fn Document(&self) -> Result<IDispatch> {
        Ok(Doc {
            hwnd: self.hwnd,
            dir: self.dir.clone(),
        }
        .into())
    }
    fn TopLevelContainer(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn Type(&self) -> Result<BSTR> {
        nope()
    }
    fn Left(&self) -> Result<i32> {
        nope()
    }
    fn SetLeft(&self, _: i32) -> Result<()> {
        nope()
    }
    fn Top(&self) -> Result<i32> {
        nope()
    }
    fn SetTop(&self, _: i32) -> Result<()> {
        nope()
    }
    fn Width(&self) -> Result<i32> {
        nope()
    }
    fn SetWidth(&self, _: i32) -> Result<()> {
        nope()
    }
    fn Height(&self) -> Result<i32> {
        nope()
    }
    fn SetHeight(&self, _: i32) -> Result<()> {
        nope()
    }
    fn LocationName(&self) -> Result<BSTR> {
        Ok(BSTR::from(url(&self.dir)))
    }
    fn LocationURL(&self) -> Result<BSTR> {
        Ok(BSTR::from(url(&self.dir)))
    }
    fn Busy(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
}
impl IWebBrowserApp_Impl for Browser_Impl {
    fn Quit(&self) -> Result<()> {
        nope()
    }
    fn ClientToWindow(&self, _: *mut i32, _: *mut i32) -> Result<()> {
        nope()
    }
    fn PutProperty(&self, _: &BSTR, _: &VARIANT) -> Result<()> {
        nope()
    }
    fn GetProperty(&self, _: &BSTR) -> Result<VARIANT> {
        nope()
    }
    fn Name(&self) -> Result<BSTR> {
        nope()
    }
    fn HWND(&self) -> Result<SHANDLE_PTR> {
        Ok(SHANDLE_PTR(self.hwnd))
    }
    fn FullName(&self) -> Result<BSTR> {
        nope()
    }
    fn Path(&self) -> Result<BSTR> {
        nope()
    }
    fn Visible(&self) -> Result<VARIANT_BOOL> {
        Ok(VARIANT_TRUE)
    }
    fn SetVisible(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
    fn StatusBar(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetStatusBar(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
    fn StatusText(&self) -> Result<BSTR> {
        nope()
    }
    fn SetStatusText(&self, _: &BSTR) -> Result<()> {
        nope()
    }
    fn ToolBar(&self) -> Result<i32> {
        nope()
    }
    fn SetToolBar(&self, _: i32) -> Result<()> {
        nope()
    }
    fn MenuBar(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetMenuBar(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
    fn FullScreen(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetFullScreen(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
}
impl IWebBrowser2_Impl for Browser_Impl {
    fn Navigate2(
        &self,
        _: *const VARIANT,
        _: *const VARIANT,
        _: *const VARIANT,
        _: *const VARIANT,
        _: *const VARIANT,
    ) -> Result<()> {
        nope()
    }
    fn QueryStatusWB(&self, _: OLECMDID) -> Result<OLECMDF> {
        nope()
    }
    fn ExecWB(
        &self,
        _: OLECMDID,
        _: OLECMDEXECOPT,
        _: *const VARIANT,
        _: *mut VARIANT,
    ) -> Result<()> {
        nope()
    }
    fn ShowBrowserBar(
        &self,
        _: *const VARIANT,
        _: *const VARIANT,
        _: *const VARIANT,
    ) -> Result<()> {
        nope()
    }
    fn ReadyState(&self) -> Result<READYSTATE> {
        nope()
    }
    fn Offline(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetOffline(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
    fn Silent(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetSilent(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
    fn RegisterAsBrowser(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetRegisterAsBrowser(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
    fn RegisterAsDropTarget(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetRegisterAsDropTarget(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
    fn TheaterMode(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetTheaterMode(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
    fn AddressBar(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetAddressBar(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
    fn Resizable(&self) -> Result<VARIANT_BOOL> {
        nope()
    }
    fn SetResizable(&self, _: VARIANT_BOOL) -> Result<()> {
        nope()
    }
}
