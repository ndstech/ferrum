//! Remembers the main window's size, position and maximized state across restarts.
//!
//! Backend-owned: the state lives in its own small JSON file in the config dir (the test profile's
//! config dir under `FERRUM_PROFILE_DIR`, so tests never touch the real user's file). There is no
//! command for it, so the webview can neither read nor write it. The file is untrusted at read
//! time: it is size-capped, parsed field by field, bounded, and anything odd means "no saved state".
//!
//! All numbers are PHYSICAL pixels in virtual-desktop coordinates. The restore plan is computed per
//! monitor (work area plus scale factor) so the 1024x640 logical minimum is honoured on any DPI.
//! The pure logic (parse, plan, bookkeeping) is separate from the Tauri glue below.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const FILE_NAME: &str = "window-state.json";
const MAX_FILE_BYTES: u64 = 16 * 1024;
/// Logical minimum size (kept in sync with `minWidth`/`minHeight` in tauri.conf.json).
pub const MIN_LOGICAL: (u32, u32) = (1024, 640);
const COORD_LIMIT: i64 = 100_000;
const SIZE_MIN: i64 = 200;
const SIZE_MAX: i64 = 100_000;
/// Part of the saved rectangle that must lie on some monitor's work area to be restored in place.
const MIN_VISIBLE_PERCENT: u64 = 50;
const SAVE_DEBOUNCE: Duration = Duration::from_millis(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    fn right(&self) -> i64 {
        i64::from(self.x) + i64::from(self.w)
    }
    fn bottom(&self) -> i64 {
        i64::from(self.y) + i64::from(self.h)
    }
    fn intersection_area(&self, other: &Rect) -> u64 {
        let w = self.right().min(other.right()) - i64::from(self.x.max(other.x));
        let h = self.bottom().min(other.bottom()) - i64::from(self.y.max(other.y));
        if w <= 0 || h <= 0 {
            0
        } else {
            w as u64 * h as u64
        }
    }
}

/// What is persisted: the NORMAL (restored) rectangle, if known, and whether the window was maximized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedState {
    pub normal: Option<Rect>,
    pub maximized: bool,
}

/// A connected monitor: work area (physical) and scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub work: Rect,
    pub scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Normal rectangle to apply first (`None`: keep the configured default size).
    pub rect: Option<Rect>,
    pub maximize: bool,
}

/// Parse the file content. `None` for anything that is not a well-formed, in-bounds state.
pub fn parse(text: &str) -> Option<SavedState> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let obj = v.as_object()?;
    let maximized = obj.get("maximized")?.as_bool()?;
    let num = |k: &str, lo: i64, hi: i64| -> Option<i64> {
        let n = obj.get(k)?.as_i64()?;
        (lo..=hi).contains(&n).then_some(n)
    };
    let normal = (|| {
        Some(Rect {
            x: num("x", -COORD_LIMIT, COORD_LIMIT)? as i32,
            y: num("y", -COORD_LIMIT, COORD_LIMIT)? as i32,
            w: num("width", SIZE_MIN, SIZE_MAX)? as u32,
            h: num("height", SIZE_MIN, SIZE_MAX)? as u32,
        })
    })();
    Some(SavedState { normal, maximized })
}

pub fn serialize(state: &SavedState) -> String {
    let mut v = serde_json::json!({ "version": 1, "maximized": state.maximized });
    if let Some(r) = state.normal {
        v["x"] = r.x.into();
        v["y"] = r.y.into();
        v["width"] = r.w.into();
        v["height"] = r.h.into();
    }
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

fn min_physical(scale: f64) -> (u32, u32) {
    let s = if scale.is_finite() && scale > 0.0 {
        scale.clamp(0.5, 8.0)
    } else {
        1.0
    };
    (
        (f64::from(MIN_LOGICAL.0) * s).ceil() as u32,
        (f64::from(MIN_LOGICAL.1) * s).ceil() as u32,
    )
}

/// Move `r` into `area` (size first, then position), keeping at least the DPI-scaled minimum size
/// unless the work area itself is smaller.
fn clamp_into(r: Rect, area: &Area) -> Rect {
    let (min_w, min_h) = min_physical(area.scale);
    let w = r.w.max(min_w).min(area.work.w);
    let h = r.h.max(min_h).min(area.work.h);
    let x = i64::from(r.x)
        .min(area.work.right() - i64::from(w))
        .max(i64::from(area.work.x));
    let y = i64::from(r.y)
        .min(area.work.bottom() - i64::from(h))
        .max(i64::from(area.work.y));
    Rect {
        x: x as i32,
        y: y as i32,
        w,
        h,
    }
}

/// Decide how to start. First run (no saved state) is maximized. A saved rectangle that is not at
/// least half visible on a connected monitor is dropped and the window starts maximized instead
/// (on the primary monitor, where a window without a position opens). Otherwise it is clamped into
/// the work area that shows most of it.
pub fn plan(saved: Option<SavedState>, areas: &[Area]) -> Plan {
    let Some(saved) = saved else {
        return Plan {
            rect: None,
            maximize: true,
        };
    };
    let Some(rect) = saved.normal else {
        return Plan {
            rect: None,
            maximize: saved.maximized,
        };
    };
    let best = areas
        .iter()
        .map(|a| (rect.intersection_area(&a.work), a))
        .filter(|(area, _)| *area > 0)
        .max_by_key(|(area, _)| *area);
    let total = u64::from(rect.w) * u64::from(rect.h);
    match best {
        Some((visible, area)) if visible * 100 >= total * MIN_VISIBLE_PERCENT => Plan {
            rect: Some(clamp_into(rect, area)),
            maximize: saved.maximized,
        },
        _ => Plan {
            rect: None,
            maximize: true,
        },
    }
}

/// Live bookkeeping: the last known normal rectangle and maximized flag.
#[derive(Debug, Default)]
pub struct Tracker {
    normal: Option<Rect>,
    maximized: bool,
}

impl Tracker {
    pub const fn new() -> Self {
        Self {
            normal: None,
            maximized: false,
        }
    }

    pub fn seed(&mut self, saved: &SavedState) {
        self.normal = saved.normal;
        self.maximized = saved.maximized;
    }

    /// Observe the window. A minimized window is ignored entirely (its position is bogus and it is
    /// never persisted: the state stays the one from before the minimize). A maximized window keeps
    /// the previous normal rectangle. A normal window updates it, unless it is implausibly small.
    pub fn observe(&mut self, minimized: bool, maximized: bool, rect: Rect) {
        if minimized {
            return;
        }
        self.maximized = maximized;
        if !maximized && rect.w >= SIZE_MIN as u32 && rect.h >= SIZE_MIN as u32 {
            self.normal = Some(rect);
        }
    }

    pub fn snapshot(&self) -> SavedState {
        SavedState {
            normal: self.normal,
            maximized: self.maximized,
        }
    }
}

// ---- file IO ----

/// Read and parse the state file. Missing, oversized, unreadable or garbage: `None`.
pub fn load_from(dir: &Path) -> Option<SavedState> {
    let path = dir.join(FILE_NAME);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    parse(&std::fs::read_to_string(&path).ok()?)
}

/// Atomic write (temp + rename); never leaves a half file.
pub fn save_to(dir: &Path, state: &SavedState) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!("{FILE_NAME}.tmp-{}-{seq}", std::process::id()));
    std::fs::write(&tmp, serialize(state))?;
    std::fs::rename(&tmp, dir.join(FILE_NAME)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

// ---- Tauri glue ----

static DIR: OnceLock<PathBuf> = OnceLock::new();
static TRACKER: Mutex<Tracker> = Mutex::new(Tracker::new());
static SAVE_PENDING: Mutex<bool> = Mutex::new(false);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn areas<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) -> Vec<Area> {
    window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let w = m.work_area();
            Area {
                work: Rect {
                    x: w.position.x,
                    y: w.position.y,
                    w: w.size.width,
                    h: w.size.height,
                },
                scale: m.scale_factor(),
            }
        })
        .collect()
}

/// Apply the saved state to the (still hidden) main window, then show it. The window is always
/// shown, whatever fails here.
pub fn restore_and_show<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>, dir: Option<PathBuf>) {
    use tauri::{PhysicalPosition, PhysicalSize};
    if let Some(dir) = dir {
        let saved = load_from(&dir);
        let plan = plan(saved, &areas(window));
        // Seed with what is about to be applied; a first-run maximize has no normal rectangle yet.
        lock(&TRACKER).seed(&SavedState {
            normal: plan.rect.or(saved.and_then(|s| s.normal)),
            maximized: plan.maximize,
        });
        if let Some(r) = plan.rect {
            let _ = window.set_position(PhysicalPosition::new(r.x, r.y));
            let _ = window.set_size(PhysicalSize::new(r.w, r.h));
        }
        let _ = DIR.set(dir);
    }
    let maximize = plan_maximize_flag();
    if maximize {
        let _ = window.maximize();
    }
    let _ = window.show();
}

fn plan_maximize_flag() -> bool {
    lock(&TRACKER).snapshot().maximized
}

/// Move/resize/close hook for the main window: update bookkeeping and schedule a debounced save.
pub fn on_window_event<R: tauri::Runtime>(window: &tauri::Window<R>, event: &tauri::WindowEvent) {
    if window.label() != "main" || DIR.get().is_none() {
        return;
    }
    match event {
        tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
            observe(window);
            schedule_save();
        }
        tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed => {
            if !matches!(event, tauri::WindowEvent::Destroyed) {
                observe(window);
            }
            save_now();
        }
        _ => {}
    }
}

fn observe<R: tauri::Runtime>(window: &tauri::Window<R>) {
    let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) else {
        return;
    };
    let minimized = window.is_minimized().unwrap_or(false);
    let maximized = window.is_maximized().unwrap_or(false);
    lock(&TRACKER).observe(
        minimized,
        maximized,
        Rect {
            x: pos.x,
            y: pos.y,
            w: size.width,
            h: size.height,
        },
    );
}

fn schedule_save() {
    {
        let mut pending = lock(&SAVE_PENDING);
        if *pending {
            return;
        }
        *pending = true;
    }
    std::thread::spawn(|| {
        std::thread::sleep(SAVE_DEBOUNCE);
        *lock(&SAVE_PENDING) = false;
        save_now();
    });
}

/// Persist the tracker (also called on exit). Failures are logged, never fatal.
pub fn save_now() {
    let Some(dir) = DIR.get() else { return };
    let state = lock(&TRACKER).snapshot();
    if let Err(e) = save_to(dir, &state) {
        log::warn!("window state not saved: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: i32, y: i32, w: u32, h: u32, scale: f64) -> Area {
        Area {
            work: Rect { x, y, w, h },
            scale,
        }
    }
    fn r(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }
    fn st(normal: Option<Rect>, maximized: bool) -> SavedState {
        SavedState { normal, maximized }
    }

    #[test]
    fn first_run_is_maximized() {
        let p = plan(None, &[area(0, 0, 1920, 1040, 1.0)]);
        assert_eq!(
            p,
            Plan {
                rect: None,
                maximize: true
            }
        );
    }

    #[test]
    fn parse_roundtrip_and_garbage() {
        let s = st(Some(r(-100, 20, 1440, 900)), true);
        assert_eq!(parse(&serialize(&s)), Some(s));
        let s2 = st(None, false);
        assert_eq!(parse(&serialize(&s2)), Some(s2));
        for bad in [
            "",
            "null",
            "[]",
            "{}",
            "{\"maximized\":1}",
            "not json",
            "{\"maximized\":true,\"x\":\"a\",\"y\":1,\"width\":900,\"height\":700}",
        ] {
            // Bad rectangle fields never panic; a missing/typed-wrong `maximized` is rejected.
            let _ = parse(bad);
        }
        assert_eq!(parse(""), None);
        assert_eq!(parse("{}"), None);
        assert_eq!(parse("{\"maximized\":1}"), None);
        // Wrong-typed rectangle: ignored, maximized flag kept.
        assert_eq!(
            parse("{\"maximized\":true,\"x\":\"a\",\"y\":1,\"width\":900,\"height\":700}"),
            Some(st(None, true))
        );
    }

    #[test]
    fn parse_bounds_numbers() {
        let huge = "{\"maximized\":false,\"x\":0,\"y\":0,\"width\":99999999,\"height\":700}";
        assert_eq!(parse(huge), Some(st(None, false)));
        let tiny = "{\"maximized\":false,\"x\":0,\"y\":0,\"width\":5,\"height\":5}";
        assert_eq!(parse(tiny), Some(st(None, false)));
        let far = "{\"maximized\":false,\"x\":2147483647,\"y\":0,\"width\":900,\"height\":700}";
        assert_eq!(parse(far), Some(st(None, false)));
        let float = "{\"maximized\":false,\"x\":1.5,\"y\":0,\"width\":900,\"height\":700}";
        assert_eq!(parse(float), Some(st(None, false)));
    }

    #[test]
    fn visible_rect_is_kept() {
        let a = [area(0, 0, 1920, 1040, 1.0)];
        let p = plan(Some(st(Some(r(100, 100, 1200, 800)), false)), &a);
        assert_eq!(p.rect, Some(r(100, 100, 1200, 800)));
        assert!(!p.maximize);
    }

    #[test]
    fn maximized_flag_is_kept_with_normal_rect() {
        let a = [area(0, 0, 1920, 1040, 1.0)];
        let p = plan(Some(st(Some(r(100, 100, 1200, 800)), true)), &a);
        assert_eq!(p.rect, Some(r(100, 100, 1200, 800)));
        assert!(p.maximize);
    }

    #[test]
    fn unplugged_monitor_falls_back_to_maximized() {
        // Saved on a second monitor to the right that is gone.
        let a = [area(0, 0, 1920, 1040, 1.0)];
        let p = plan(Some(st(Some(r(2000, 100, 1200, 800)), false)), &a);
        assert_eq!(
            p,
            Plan {
                rect: None,
                maximize: true
            }
        );
    }

    #[test]
    fn mostly_offscreen_falls_back_but_mostly_visible_is_clamped() {
        let a = [area(0, 0, 1920, 1040, 1.0)];
        // 10% visible: fallback.
        let p = plan(Some(st(Some(r(1800, 100, 1200, 800)), false)), &a);
        assert!(p.rect.is_none() && p.maximize);
        // 75% visible: pushed back inside.
        let p = plan(Some(st(Some(r(1200, 300, 1200, 800)), false)), &a);
        assert_eq!(p.rect, Some(r(720, 240, 1200, 800)));
    }

    #[test]
    fn oversize_is_shrunk_and_min_size_is_dpi_scaled() {
        let a = [area(0, 0, 1280, 720, 1.0)];
        let p = plan(Some(st(Some(r(0, 0, 1400, 900)), false)), &a);
        assert_eq!(p.rect, Some(r(0, 0, 1280, 720)));
        // 150% DPI: minimum is 1536x960 physical.
        let a = [area(0, 0, 3840, 2100, 1.5)];
        let p = plan(Some(st(Some(r(10, 10, 800, 500)), false)), &a);
        assert_eq!(p.rect, Some(r(10, 10, 1536, 960)));
    }

    #[test]
    fn negative_coordinates_on_a_left_monitor() {
        let a = [
            area(-1920, 0, 1920, 1040, 1.0),
            area(0, 0, 2560, 1400, 1.25),
        ];
        let p = plan(Some(st(Some(r(-1800, 50, 1200, 800)), false)), &a);
        assert_eq!(p.rect, Some(r(-1800, 50, 1200, 800)));
        // Straddling: the monitor with more of it wins and the window is moved fully onto it.
        let p = plan(Some(st(Some(r(-300, 50, 1200, 800)), false)), &a);
        assert_eq!(p.rect, Some(r(0, 50, 1280, 800)));
    }

    #[test]
    fn bad_scale_never_panics() {
        for s in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let a = [area(0, 0, 1920, 1040, s)];
            let _ = plan(Some(st(Some(r(0, 0, 900, 700)), false)), &a);
        }
    }

    #[test]
    fn tracker_keeps_normal_rect_while_maximized() {
        let mut t = Tracker::new();
        t.observe(false, false, r(50, 60, 1300, 800));
        t.observe(false, true, r(-8, -8, 1936, 1056));
        let s = t.snapshot();
        assert!(s.maximized);
        assert_eq!(s.normal, Some(r(50, 60, 1300, 800)));
        t.observe(false, false, r(60, 70, 1200, 700));
        assert_eq!(t.snapshot(), st(Some(r(60, 70, 1200, 700)), false));
    }

    #[test]
    fn tracker_ignores_minimized_window() {
        let mut t = Tracker::new();
        t.observe(false, true, r(0, 0, 1920, 1040));
        t.observe(true, false, r(-32000, -32000, 160, 28));
        let s = t.snapshot();
        assert!(s.maximized);
        assert_eq!(s.normal, None);
    }

    #[test]
    fn io_roundtrip_oversize_and_garbage_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_from(dir.path()), None);
        let s = st(Some(r(1, 2, 1100, 700)), true);
        save_to(dir.path(), &s).unwrap();
        assert_eq!(load_from(dir.path()), Some(s));
        std::fs::write(dir.path().join(FILE_NAME), vec![b'x'; 100_000]).unwrap();
        assert_eq!(load_from(dir.path()), None);
        std::fs::write(dir.path().join(FILE_NAME), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(load_from(dir.path()), None);
    }
}
