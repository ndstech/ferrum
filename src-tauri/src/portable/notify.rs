//! Arrival and removal of portable devices, from the PnP manager. A callback, not a poll: with no
//! device connected nothing runs.

/// A removal; the PnP id when the event carried one.
pub struct Removed(pub Option<String>);

#[cfg(windows)]
pub fn watch(changed: impl Fn(Option<Removed>) + Send + Sync + 'static) {
    use std::sync::OnceLock;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
        CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
        CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification, CR_SUCCESS,
        HCMNOTIFICATION,
    };
    use windows::Win32::Devices::PortableDevices::GUID_DEVINTERFACE_WPD;

    type Sink = Box<dyn Fn(Option<Removed>) + Send + Sync>;
    static SINK: OnceLock<Sink> = OnceLock::new();

    unsafe extern "system" fn callback(
        _handle: HCMNOTIFICATION,
        _context: *const core::ffi::c_void,
        action: CM_NOTIFY_ACTION,
        data: *const CM_NOTIFY_EVENT_DATA,
        size: u32,
    ) -> u32 {
        if (action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL
            || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL)
            && let Some(sink) = SINK.get()
        {
            // A panic must not unwind into the PnP manager.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let removed = (action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL).then(|| {
                    // SAFETY: for an interface event `data` is `size` bytes holding a
                    // NUL-terminated symbolic link.
                    Removed(unsafe { symbolic_link(data, size) })
                });
                sink(removed)
            }));
        }
        0 // ERROR_SUCCESS
    }

    /// The interface path of the event, which is the PnP id the device list reports.
    unsafe fn symbolic_link(data: *const CM_NOTIFY_EVENT_DATA, size: u32) -> Option<String> {
        if data.is_null() {
            return None;
        }
        // SAFETY: the union member of an interface event.
        let start =
            unsafe { std::ptr::addr_of!((*data).u.DeviceInterface.SymbolicLink).cast::<u16>() };
        let room = (size as usize).saturating_sub(start as usize - data as usize) / 2;
        let mut len = 0;
        // SAFETY: stays inside the `size` bytes of the event.
        while len < room.min(super::MAX_ID_UNITS) && unsafe { *start.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: `len` units were just read.
        let link = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(start, len) });
        (!link.is_empty()).then_some(link)
    }

    if SINK.set(Box::new(changed)).is_err() {
        return; // registered before
    }
    let mut filter = CM_NOTIFY_FILTER {
        cbSize: std::mem::size_of::<CM_NOTIFY_FILTER>() as u32,
        FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
        ..Default::default()
    };
    filter.u.DeviceInterface.ClassGuid = GUID_DEVINTERFACE_WPD;
    let mut handle = HCMNOTIFICATION::default();
    // SAFETY: `filter` and `handle` are valid for the call; the callback is a plain function with
    // no context pointer. The registration lives as long as the process (never unregistered).
    let status = unsafe { CM_Register_Notification(&filter, None, Some(callback), &mut handle) };
    if status != CR_SUCCESS {
        log::warn!(
            "portable device notifications are not available ({})",
            status.0
        );
    }
}

#[cfg(not(windows))]
pub fn watch(_changed: impl Fn(Option<Removed>) + Send + Sync + 'static) {}
