//! Ends the process when closing Ferrum gets stuck.
//!
//! Destroying the main window closes its WebView2 controller, a call into another process
//! (msedgewebview2.exe) made on the UI thread. When that process does not answer, the UI thread
//! waits forever: the window is gone or frozen, Ferrum keeps running, and an upgrade cannot replace
//! ferrum.exe. Nothing on the UI thread can get out of that, so a separate thread watches the two
//! phases of an exit and ends the process when one takes too long:
//! 1. from the decision to close until the UI thread works again after the window is gone
//!    ([`closing`]),
//! 2. from the end of the event loop until the process ends ([`exiting`]).
//!
//! The `Destroyed` event alone does not end phase 1: tauri-runtime-wry sends it BEFORE it drops the
//! webview, and the drop is the call that can get stuck. So after `Destroyed` the UI thread must
//! also answer a task (a search window is still open) or reach the end of the event loop.
//!
//! It is armed only after the close was decided, so it never cuts a confirmation dialog short.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// Normal: well under a second.
pub const CLOSE_LIMIT: Duration = Duration::from_secs(5);
/// Longer than `stop_host`'s own wait for a run in progress (3 s).
pub const EXIT_LIMIT: Duration = Duration::from_secs(8);
/// Longest wait for the automation host to be released before the process is ended.
const RELEASE_LIMIT: Duration = Duration::from_secs(4);
const TICK: Duration = Duration::from_millis(50);

/// Number of the close being watched; 0 = none. A cancelled close makes its watcher stop.
static WATCHED: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);
static WINDOW_GONE: AtomicBool = AtomicBool::new(false);
static EXITING: AtomicBool = AtomicBool::new(false);

/// Waits until `done` or until `limit` has passed; true when done. Counts ticks, not the clock:
/// a PC that sleeps in the middle must not look like a hang.
fn wait_for(limit: Duration, tick: Duration, done: impl Fn() -> bool) -> bool {
    let ticks = limit.as_millis().div_ceil(tick.as_millis().max(1));
    for _ in 0..ticks {
        if done() {
            return true;
        }
        std::thread::sleep(tick);
    }
    done()
}

/// The main window is about to be destroyed (the close was decided).
pub fn closing<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
    if WATCHED
        .compare_exchange(0, id, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return; // already watched
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let asked = AtomicBool::new(false);
        let answered = Arc::new(AtomicBool::new(false));
        let done = || {
            if WINDOW_GONE.load(Ordering::SeqCst) && !asked.swap(true, Ordering::SeqCst) {
                let answered = answered.clone();
                let _ = app.run_on_main_thread(move || answered.store(true, Ordering::SeqCst));
            }
            answered.load(Ordering::SeqCst)
                || EXITING.load(Ordering::SeqCst)
                || WATCHED.load(Ordering::SeqCst) != id
        };
        if wait_for(CLOSE_LIMIT, TICK, done) {
            return;
        }
        // The UI thread is stuck, so `RunEvent::Exit` will not run: release the automation host
        // here (LC-2). On its own thread, because that must not get stuck either.
        let released = Arc::new(AtomicBool::new(false));
        let (flag, host) = (released.clone(), app.clone());
        std::thread::spawn(move || {
            crate::automation::commands::stop_host(&host);
            flag.store(true, Ordering::SeqCst);
        });
        wait_for(RELEASE_LIMIT, TICK, || released.load(Ordering::SeqCst));
        // It may have recovered meanwhile. (With a search window still open, automation then stays
        // off until the next start.)
        if !done() {
            end_process("the main window did not close in time");
        }
    });
}

/// The window could not be destroyed and stays usable: stop watching this close.
pub fn cancelled() {
    WATCHED.store(0, Ordering::SeqCst);
}

/// The main window's `Destroyed` event.
pub fn window_gone() {
    WINDOW_GONE.store(true, Ordering::SeqCst);
}

/// The event loop has ended; the exit handlers run next.
pub fn exiting() {
    EXITING.store(true, Ordering::SeqCst);
    std::thread::spawn(|| {
        std::thread::sleep(EXIT_LIMIT);
        end_process("the exit handlers did not finish in time");
    });
}

fn end_process(why: &str) {
    log::warn!("ending the process: {why}");
    // Not `std::process::exit`: that runs DLL detach code, which can wait for the stuck thread.
    #[cfg(windows)]
    // SAFETY: the pseudo handle of this process is always valid; the call does not return.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::abort();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn stops_waiting_as_soon_as_it_is_done() {
        let calls = AtomicU32::new(0);
        assert!(wait_for(
            Duration::from_secs(60),
            Duration::from_millis(1),
            || { calls.fetch_add(1, Ordering::SeqCst) == 2 }
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn reports_a_stuck_phase_and_checks_once_more_at_the_end() {
        let calls = AtomicU32::new(0);
        assert!(!wait_for(
            Duration::from_millis(5),
            Duration::from_millis(1),
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                false
            }
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 6);
    }

    #[test]
    fn the_exit_limit_leaves_room_for_the_automation_host() {
        assert!(EXIT_LIMIT > Duration::from_secs(3));
    }
}
