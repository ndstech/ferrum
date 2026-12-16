//! FER-604: hands an `--open` request to a Ferrum that is already running.
//!
//! The shell starts `ferrum.exe --open "<folder>"` for every folder it opens. When a Ferrum is
//! already running, that new process passes the path over a local named pipe and exits, so the
//! folder opens in the running window instead of a second Ferrum.
//!
//! Security:
//! - The pipe is local only (`PIPE_REJECT_REMOTE_CLIENTS`) with a protected DACL for the current
//!   user (same SDDL as the fast-scan pipe), and the first instance owns the name
//!   (`FILE_FLAG_FIRST_PIPE_INSTANCE`).
//! - The client sends only if the server process runs the same exe as itself, so another program
//!   that grabbed the name never receives paths.
//! - The message is one path, at most [`MAX_MESSAGE`] bytes, checked again by
//!   `target::normalize` on the receiving side. It can only make a pane navigate.

/// Prefix of every message; a different version is ignored.
pub const MAGIC: &[u8] = b"FERRUM-OPEN/1\n";
pub const MAX_MESSAGE: usize = MAGIC.len() + 4 * super::target::MAX_PATH_CHARS;

/// Message bytes for a path. Pure for testability.
pub fn encode(path: &str) -> Vec<u8> {
    let mut v = MAGIC.to_vec();
    v.extend_from_slice(path.as_bytes());
    v
}

/// The path in a received message, if it is well formed. Pure for testability.
pub fn decode(msg: &[u8]) -> Option<String> {
    if msg.len() > MAX_MESSAGE {
        return None;
    }
    let body = msg.strip_prefix(MAGIC)?;
    let s = std::str::from_utf8(body).ok()?;
    super::target::normalize(s)
}

#[cfg(windows)]
pub use imp::{send_to_running, serve};

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GENERIC_WRITE, GetLastError, HANDLE,
        INVALID_HANDLE_VALUE, LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, OPEN_EXISTING,
        PIPE_ACCESS_INBOUND, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
    };
    use windows_sys::Win32::System::IO::CancelSynchronousIo;
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentThreadId, OpenProcess, OpenThread, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, THREAD_TERMINATE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

    struct Handle(HANDLE);
    // SAFETY: a kernel handle is a plain value usable from any thread; Drop closes it once.
    unsafe impl Send for Handle {}
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn pipe_name() -> Option<String> {
        let sid = crate::fast_scan::current_user_sid().ok()?;
        Some(format!(r"\\.\pipe\ferrum-open-{sid}"))
    }

    fn image_of(pid: u32) -> Option<String> {
        let h = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) });
        if h.0.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 32_768];
        let mut len = buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
        } == 0
        {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }

    /// Gives `path` to a running Ferrum. `true` = delivered, this process can exit.
    pub fn send_to_running(path: &str) -> bool {
        let Some(name) = pipe_name() else {
            return false;
        };
        let w = wide(&name);
        // A running Ferrum answers at once; don't keep the user waiting when there is none.
        // Several folders opened together race for the one pipe instance: retry while busy.
        let deadline = Instant::now() + Duration::from_millis(1500);
        let h = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || unsafe { WaitNamedPipeW(w.as_ptr(), left.as_millis() as u32) } == 0
            {
                return false;
            }
            let raw = unsafe {
                CreateFileW(
                    w.as_ptr(),
                    GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    std::ptr::null_mut(),
                )
            };
            if raw != INVALID_HANDLE_VALUE {
                break Handle(raw);
            }
            if unsafe { GetLastError() } != ERROR_PIPE_BUSY {
                return false;
            }
        };
        let mut pid = 0u32;
        if unsafe { GetNamedPipeServerProcessId(h.0, &mut pid) } == 0 {
            return false;
        }
        let (Some(theirs), Ok(mine)) = (image_of(pid), std::env::current_exe()) else {
            return false;
        };
        if !theirs.eq_ignore_ascii_case(&mine.to_string_lossy()) {
            log::warn!("open pipe served by another program; not sending");
            return false;
        }
        // We were started by the shell, which may bring windows forward; pass that right on.
        unsafe { AllowSetForegroundWindow(pid) };
        let msg = encode(path);
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                h.0,
                msg.as_ptr(),
                msg.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        } != 0
            && written as usize == msg.len();
        if ok {
            unsafe { FlushFileBuffers(h.0) };
        }
        ok
    }

    /// Serves the pipe on its own thread for the life of the process; every valid path goes to
    /// `deliver`. If another Ferrum owns the name, retries every 10 s (it may exit).
    pub fn serve(deliver: impl Fn(String) + Send + 'static) {
        std::thread::Builder::new()
            .name("ferrum-open-pipe".into())
            .spawn(move || {
                let Some(name) = pipe_name() else {
                    log::warn!("open pipe: user SID unknown; not serving");
                    return;
                };
                loop {
                    match create(&name) {
                        Some(h) => run(h, &deliver),
                        None => std::thread::sleep(Duration::from_secs(10)),
                    }
                }
            })
            .map(|_| ())
            .unwrap_or_else(|e| log::warn!("open pipe thread: {e}"));
    }

    fn create(name: &str) -> Option<Handle> {
        let sid = crate::fast_scan::current_user_sid().ok()?;
        let sddl = wide(&crate::fast_scan::pipe_sddl(&sid));
        let mut psd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut psd,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return None;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: psd,
            bInheritHandle: 0,
        };
        let w = wide(name);
        let raw = unsafe {
            CreateNamedPipeW(
                w.as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                MAX_MESSAGE as u32,
                0,
                &sa,
            )
        };
        unsafe { LocalFree(psd) };
        (raw != INVALID_HANDLE_VALUE).then_some(Handle(raw))
    }

    const READ_TIMEOUT: Duration = Duration::from_secs(2);

    /// Cancels the arming thread's blocking I/O unless dropped within the timeout.
    struct Watchdog {
        done: std::sync::mpsc::Sender<()>,
    }
    impl Watchdog {
        fn arm(timeout: Duration) -> Option<Self> {
            let thread = unsafe { OpenThread(THREAD_TERMINATE, 0, GetCurrentThreadId()) };
            if thread.is_null() {
                return None;
            }
            let thread = Handle(thread);
            let (done, rx) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || {
                let thread = thread; // move the whole Handle (it closes the thread handle)
                if rx.recv_timeout(timeout) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                    unsafe { CancelSynchronousIo(thread.0) };
                }
            });
            Some(Self { done })
        }
    }
    impl Drop for Watchdog {
        fn drop(&mut self) {
            let _ = self.done.send(());
        }
    }

    fn run(h: Handle, deliver: &impl Fn(String)) {
        loop {
            let connected = unsafe { ConnectNamedPipe(h.0, std::ptr::null_mut()) } != 0
                || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
            if connected {
                // A client that connects and never writes must not wedge the server:
                // after READ_TIMEOUT the blocking read is cancelled.
                let watchdog = Watchdog::arm(READ_TIMEOUT);
                let mut msg = Vec::new();
                let mut chunk = vec![0u8; 16 * 1024];
                loop {
                    let mut read = 0u32;
                    let ok = unsafe {
                        ReadFile(
                            h.0,
                            chunk.as_mut_ptr(),
                            chunk.len() as u32,
                            &mut read,
                            std::ptr::null_mut(),
                        )
                    } != 0;
                    if read > 0 {
                        msg.extend_from_slice(&chunk[..read as usize]);
                    }
                    if !ok || read == 0 || msg.len() > MAX_MESSAGE {
                        break;
                    }
                }
                drop(watchdog);
                if let Some(path) = decode(&msg) {
                    deliver(path);
                }
            }
            if unsafe { DisconnectNamedPipe(h.0) } == 0 && !connected {
                return; // broken handle: let the caller create a new one
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_rejects() {
        assert_eq!(
            decode(&encode(r"C:\Users\a")).as_deref(),
            Some(r"C:\Users\a")
        );
        assert_eq!(decode(b"FERRUM-OPEN/2\nC:\\x"), None);
        assert_eq!(decode(b"C:\\x"), None);
        assert_eq!(decode(&encode("relative")), None);
        let mut big = encode("C:\\");
        big.resize(MAX_MESSAGE + 1, b'a');
        assert_eq!(decode(&big), None);
        assert_eq!(decode(&[MAGIC, &[0xff, 0xfe][..]].concat()), None);
    }
}
