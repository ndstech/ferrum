//! Arrival and removal of portable devices, from the PnP manager. A callback, not a poll: with no
//! device connected nothing runs.

#[cfg(windows)]
pub fn watch(changed: impl Fn() + Send + Sync + 'static) {
    use std::sync::OnceLock;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
        CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
        CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification, CR_SUCCESS,
        HCMNOTIFICATION,
    };
    use windows::Win32::Devices::PortableDevices::GUID_DEVINTERFACE_WPD;

    type Sink = Box<dyn Fn() + Send + Sync>;
    static SINK: OnceLock<Sink> = OnceLock::new();

    unsafe extern "system" fn callback(
        _handle: HCMNOTIFICATION,
        _context: *const core::ffi::c_void,
        action: CM_NOTIFY_ACTION,
        _data: *const CM_NOTIFY_EVENT_DATA,
        _size: u32,
    ) -> u32 {
        if (action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL
            || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL)
            && let Some(sink) = SINK.get()
        {
            // A panic must not unwind into the PnP manager.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(sink));
        }
        0 // ERROR_SUCCESS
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
pub fn watch(_changed: impl Fn() + Send + Sync + 'static) {}
