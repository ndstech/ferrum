//! Windows Portable Devices (WPD), the real [`PortableBackend`].
//!
//! COM: every device has one worker thread with its own multithreaded apartment ([`Worker`]).
//! The `IPortableDevice`, its content interfaces and the transfer streams live in that thread's
//! [`DeviceState`]; they are not `Send`, so the compiler keeps them there, and they are released
//! there before `CoUninitialize`. Callers only get plain data and slot numbers back.

use super::worker::{Beat, Worker};
use super::{
    MAX_DEVICES, MAX_ID_UNITS, MAX_ITEMS, PortError, PortableBackend, ROOT_OBJECT, RawDevice,
    RawObject, ReadStream, WriteStream,
};
use crate::ops::CancelToken;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::Foundation::{PROPERTYKEY, S_OK};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemAlloc,
    CoTaskMemFree, CoUninitialize, IStream, STGC_DEFAULT, STGM_READ,
};
use windows::Win32::System::Variant::{VT_DATE, VT_LPWSTR};
use windows::core::{GUID, HRESULT, Interface, PCWSTR, PWSTR};

/// Longest silence of a device before a call is given up.
const IDLE: Duration = Duration::from_secs(30);
/// A commit may make the device write out everything it buffered.
const COMMIT_IDLE: Duration = Duration::from_secs(120);
/// Worker threads that may be left blocked in a driver before new ones are refused.
const MAX_ABANDONED: usize = 8;
/// Longest name read from the driver, in UTF-16 units.
const MAX_STRING_UNITS: usize = 4096;
/// `SECURITY_IMPERSONATION` (winbase.h), what the WPD drivers expect from a client.
const SECURITY_IMPERSONATION: u32 = 0x0002_0000;
const MIN_CHUNK: u32 = 64 * 1024;
const MAX_CHUNK: u32 = 4 * 1024 * 1024;
/// OLE automation dates count days from 1899-12-30.
const OLE_UNIX_DAYS: f64 = 25_569.0;

fn win32(code: u32) -> u32 {
    0x8007_0000 | code
}

fn map_hresult(hr: HRESULT) -> PortError {
    let code = hr.0 as u32;
    let is = |list: &[u32]| list.iter().any(|c| code == win32(*c));
    // NOT_READY, GEN_FAILURE, DEVICE_NOT_CONNECTED, NO_SUCH_DEVICE, DEVICE_REMOVED.
    if is(&[21, 31, 1167, 433, 1617]) {
        PortError::Disconnected
    } else if is(&[121, 1460]) {
        PortError::Timeout
    } else if is(&[995, 1223]) {
        PortError::Cancelled
    } else if is(&[2, 3, 1168]) {
        PortError::NotFound
    } else if is(&[170]) {
        PortError::Busy
    } else if is(&[5]) {
        PortError::AccessDenied
    // DISK_FULL, or STG_E_MEDIUMFULL.
    } else if is(&[39, 112]) || code == 0x8003_0070 {
        PortError::Full
    // E_NOTIMPL, ERROR_NOT_SUPPORTED.
    } else if code == 0x8000_4001 || is(&[50]) {
        PortError::Unsupported
    } else {
        PortError::Other(format!("Device error 0x{code:08X}"))
    }
}

fn map_err(e: windows::core::Error) -> PortError {
    map_hresult(e.code())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Copy and free a string the callee allocated with `CoTaskMemAlloc`.
fn take_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    // SAFETY: a NUL-terminated string from a COM out parameter; read up to the NUL, bounded.
    let text = unsafe {
        while len < MAX_STRING_UNITS && *p.0.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p.0, len))
    };
    // SAFETY: allocated by the callee for us, freed once.
    unsafe { CoTaskMemFree(Some(p.0 as *const c_void)) };
    text
}

/// The apartment of one worker thread. Declared LAST in a state struct, so every interface is
/// released before `CoUninitialize`.
struct ComGuard(bool);

impl ComGuard {
    fn new() -> Self {
        // SAFETY: first COM call of a thread this module owns.
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx of this thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn create<T: Interface>(class: &GUID) -> Result<T, PortError> {
    // SAFETY: plain in-process activation on an initialised apartment.
    unsafe { CoCreateInstance(class, None, CLSCTX_INPROC_SERVER) }.map_err(map_err)
}

// ── Enumeration ─────────────────────────────────────────────────────────

struct ManagerState {
    manager: Option<IPortableDeviceManager>,
    _com: ComGuard,
}

/// Drives (USB sticks, SD cards) also register as WPD devices; Explorer and Ferrum already show
/// them as drives.
fn is_volume_backed(pnp: &str) -> bool {
    let id = pnp.to_ascii_lowercase();
    id.contains("wpdbusenum") || id.contains("usbstor")
}

fn enumerate(state: &mut ManagerState, beat: &Beat) -> Result<Vec<RawDevice>, PortError> {
    if state.manager.is_none() {
        state.manager = Some(create(&PortableDeviceManager)?);
    }
    let Some(manager) = &state.manager else {
        return Ok(Vec::new());
    };
    let mut count = 0u32;
    // SAFETY: a null array asks for the count only.
    unsafe {
        // A failed refresh still leaves the previous list.
        let _ = manager.RefreshDeviceList();
        manager
            .GetDevices(std::ptr::null_mut(), &mut count)
            .map_err(map_err)?;
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut ids = vec![PWSTR::null(); (count as usize).min(256)];
    let mut got = ids.len() as u32;
    // SAFETY: `ids` holds `got` pointers.
    unsafe { manager.GetDevices(ids.as_mut_ptr(), &mut got) }.map_err(map_err)?;
    let mut out = Vec::new();
    for raw in ids {
        let id = take_string(raw);
        beat.tick();
        if id.is_empty()
            || id.len() > MAX_ID_UNITS
            || is_volume_backed(&id)
            || out.len() >= MAX_DEVICES
        {
            continue;
        }
        let pnp = wide(&id);
        let mut name = [0u16; 512];
        let mut len = name.len() as u32;
        // SAFETY: NUL-terminated id; `name` holds `len` units.
        let named = unsafe {
            manager.GetDeviceFriendlyName(PCWSTR(pnp.as_ptr()), PWSTR(name.as_mut_ptr()), &mut len)
        }
        .is_ok();
        let name = if named {
            let end = name.iter().position(|u| *u == 0).unwrap_or(name.len());
            String::from_utf16_lossy(&name[..end])
        } else {
            String::new()
        };
        out.push(RawDevice { id, name });
    }
    Ok(out)
}

// ── One device ──────────────────────────────────────────────────────────

struct Open {
    content: IPortableDeviceContent,
    properties: IPortableDeviceProperties,
    device: IPortableDevice,
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: on the thread that opened it.
        unsafe {
            let _ = self.device.Close();
        }
    }
}

struct DeviceState {
    /// PnP id.
    pnp: String,
    streams: HashMap<u64, IStream>,
    next: u64,
    open: Option<Open>,
    _com: ComGuard,
}

fn values() -> Result<IPortableDeviceValues, PortError> {
    create(&PortableDeviceValues)
}

impl DeviceState {
    fn open(&mut self) -> Result<&Open, PortError> {
        if self.open.is_none() {
            let client = values()?;
            let device: IPortableDevice = create(&PortableDeviceFTM)?;
            let pnp = wide(&self.pnp);
            // SAFETY: NUL-terminated strings and keys that outlive the calls.
            unsafe {
                client
                    .SetStringValue(&WPD_CLIENT_NAME, windows::core::w!("Ferrum"))
                    .map_err(map_err)?;
                client
                    .SetUnsignedIntegerValue(
                        &WPD_CLIENT_SECURITY_QUALITY_OF_SERVICE,
                        SECURITY_IMPERSONATION,
                    )
                    .map_err(map_err)?;
                device
                    .Open(PCWSTR(pnp.as_ptr()), &client)
                    .map_err(map_err)?;
                let content = device.Content().map_err(map_err)?;
                let properties = content.Properties().map_err(map_err)?;
                self.open = Some(Open {
                    content,
                    properties,
                    device,
                });
            }
        }
        self.open.as_ref().ok_or(PortError::Disconnected)
    }

    /// Drop the connection after a disconnect, so that a later call opens it again.
    fn check<T>(&mut self, result: Result<T, PortError>) -> Result<T, PortError> {
        if matches!(result, Err(PortError::Disconnected)) {
            self.streams.clear();
            self.open = None;
        }
        result
    }

    fn keep(&mut self, stream: IStream) -> u64 {
        self.next += 1;
        self.streams.insert(self.next, stream);
        self.next
    }
}

fn keys(list: &[PROPERTYKEY]) -> Result<IPortableDeviceKeyCollection, PortError> {
    let collection: IPortableDeviceKeyCollection = create(&PortableDeviceKeyCollection)?;
    for key in list {
        // SAFETY: a key that outlives the call.
        unsafe { collection.Add(key) }.map_err(map_err)?;
    }
    Ok(collection)
}

fn date_of(values: &IPortableDeviceValues) -> i64 {
    // SAFETY: the key outlives the call; the variant is cleared when dropped, and `date` is
    // only read when its type says so.
    unsafe {
        let Ok(value) = values.GetValue(&WPD_OBJECT_DATE_MODIFIED) else {
            return 0;
        };
        if value.Anonymous.Anonymous.vt != VT_DATE {
            return 0;
        }
        let days = value.Anonymous.Anonymous.Anonymous.date;
        // An OLE date is local time without a zone; shown as is, like a FAT volume.
        let ms = (days - OLE_UNIX_DAYS) * 86_400_000.0;
        if ms.is_finite() && ms > 0.0 {
            ms as i64
        } else {
            0
        }
    }
}

fn describe(
    open: &Open,
    wanted: &IPortableDeviceKeyCollection,
    id: String,
    at_root: bool,
) -> Result<Option<RawObject>, PortError> {
    let object = wide(&id);
    // SAFETY: NUL-terminated id and a key collection that outlive the call.
    let values =
        unsafe { open.properties.GetValues(PCWSTR(object.as_ptr()), wanted) }.map_err(map_err)?;
    let string = |key: &PROPERTYKEY| {
        // SAFETY: the key outlives the call; the result is ours to free.
        unsafe { values.GetStringValue(key) }
            .map(take_string)
            .unwrap_or_default()
    };
    // SAFETY: as above.
    let guid = |key: &PROPERTYKEY| unsafe { values.GetGuidValue(key) }.ok();
    let content = guid(&WPD_OBJECT_CONTENT_TYPE);
    let functional = content == Some(WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT);
    let folder = content == Some(WPD_CONTENT_TYPE_FOLDER);
    // The device also lists non-storage functions (SMS, contacts, ...): not folders of files.
    if at_root
        && !folder
        && !(functional
            && guid(&WPD_FUNCTIONAL_OBJECT_CATEGORY) == Some(WPD_FUNCTIONAL_CATEGORY_STORAGE))
    {
        return Ok(None);
    }
    let mut name = string(&WPD_OBJECT_ORIGINAL_FILE_NAME);
    if name.is_empty() || functional {
        name = string(&WPD_OBJECT_NAME);
    }
    if name.is_empty() {
        name = id.clone();
    }
    let is_dir = folder || functional;
    // SAFETY: the key outlives the call.
    let size = unsafe { values.GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE) }.ok();
    Ok(Some(RawObject {
        id,
        name,
        is_dir,
        size: if is_dir { None } else { size },
        modified_ms: date_of(&values),
    }))
}

fn list(
    state: &mut DeviceState,
    parent: &str,
    cancel: &CancelToken,
    beat: &Beat,
) -> Result<Vec<RawObject>, PortError> {
    let wanted = keys(&[
        WPD_OBJECT_NAME,
        WPD_OBJECT_ORIGINAL_FILE_NAME,
        WPD_OBJECT_CONTENT_TYPE,
        WPD_OBJECT_SIZE,
        WPD_OBJECT_DATE_MODIFIED,
        WPD_FUNCTIONAL_OBJECT_CATEGORY,
    ])?;
    let open = state.open()?;
    let parent_id = wide(parent);
    // SAFETY: NUL-terminated id that outlives the call; no filter.
    let found = unsafe {
        open.content.EnumObjects(
            0,
            PCWSTR(parent_id.as_ptr()),
            None::<&IPortableDeviceValues>,
        )
    }
    .map_err(map_err)?;
    let mut out = Vec::new();
    // One page at a time, so a listing can be cancelled and shows progress.
    loop {
        if cancel.is_cancelled() {
            return Err(PortError::Cancelled);
        }
        let mut page = [PWSTR::null(); 32];
        let mut fetched = 0u32;
        // SAFETY: the array and the counter are valid; the enumerator fills at most its length.
        let hr = unsafe { found.Next(&mut page, &mut fetched) };
        beat.tick();
        let ids: Vec<String> = page.into_iter().map(take_string).collect();
        if hr.is_err() {
            return Err(map_hresult(hr));
        }
        for id in ids.into_iter().take(fetched as usize) {
            if cancel.is_cancelled() {
                return Err(PortError::Cancelled);
            }
            if id.is_empty() || id.len() > MAX_ID_UNITS || out.len() >= MAX_ITEMS {
                continue;
            }
            match describe(open, &wanted, id, parent == ROOT_OBJECT) {
                Ok(Some(object)) => out.push(object),
                Ok(None) => {}
                Err(PortError::Disconnected) => return Err(PortError::Disconnected),
                // One unreadable object does not hide the rest.
                Err(_) => {}
            }
            beat.tick();
        }
        if hr != S_OK || fetched == 0 || out.len() >= MAX_ITEMS {
            break;
        }
    }
    Ok(out)
}

/// Values of a new object below `parent`.
fn new_object(
    parent: &str,
    name: &str,
    content: &GUID,
) -> Result<IPortableDeviceValues, PortError> {
    let values = values()?;
    let (parent, name) = (wide(parent), wide(name));
    // SAFETY: NUL-terminated strings and keys that outlive the calls (the values are copied).
    unsafe {
        values
            .SetStringValue(&WPD_OBJECT_PARENT_ID, PCWSTR(parent.as_ptr()))
            .map_err(map_err)?;
        values
            .SetStringValue(&WPD_OBJECT_NAME, PCWSTR(name.as_ptr()))
            .map_err(map_err)?;
        values
            .SetStringValue(&WPD_OBJECT_ORIGINAL_FILE_NAME, PCWSTR(name.as_ptr()))
            .map_err(map_err)?;
        values
            .SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, content)
            .map_err(map_err)?;
    }
    Ok(values)
}

/// Cancel an unfinished data stream, which drops the object being created.
fn cancel_stream(stream: &IStream) {
    // SAFETY: on the thread that owns the stream.
    unsafe {
        match stream.cast::<IPortableDeviceDataStream>() {
            Ok(data) => {
                let _ = data.Cancel();
            }
            Err(_) => {
                let _ = stream.Revert();
            }
        }
    }
}

/// A `VT_LPWSTR` variant; its buffer is freed by the variant's drop (`PropVariantClear`).
fn string_variant(text: &str) -> Result<PROPVARIANT, PortError> {
    let units = wide(text);
    // SAFETY: the buffer is allocated with room for `units` and then owned by the variant.
    unsafe {
        let buffer = CoTaskMemAlloc(units.len() * 2) as *mut u16;
        if buffer.is_null() {
            return Err(PortError::Other("Out of memory".to_string()));
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), buffer, units.len());
        let mut value = PROPVARIANT::default();
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(buffer);
        Ok(value)
    }
}

// ── Backend ─────────────────────────────────────────────────────────────

type Device = Arc<Worker<DeviceState>>;

#[derive(Default)]
pub struct WpdBackend {
    manager: Mutex<Option<Arc<Worker<ManagerState>>>>,
    devices: Mutex<HashMap<String, Device>>,
    abandoned: Mutex<usize>,
}

impl WpdBackend {
    /// A new worker replaces a dead one, a bounded number of times.
    fn may_replace(&self) -> Result<(), PortError> {
        let mut abandoned = self.abandoned.lock().unwrap_or_else(|p| p.into_inner());
        if *abandoned >= MAX_ABANDONED {
            return Err(PortError::Timeout);
        }
        *abandoned += 1;
        Ok(())
    }

    fn manager(&self) -> Result<Arc<Worker<ManagerState>>, PortError> {
        let mut slot = self.manager.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(worker) = slot.as_ref() {
            if !worker.is_dead() {
                return Ok(worker.clone());
            }
            self.may_replace()?;
        }
        let worker = Arc::new(Worker::spawn("ferrum-portable", || {
            let com = ComGuard::new();
            ManagerState {
                manager: None,
                _com: com,
            }
        })?);
        *slot = Some(worker.clone());
        Ok(worker)
    }

    fn device(&self, pnp: &str) -> Result<Device, PortError> {
        let mut map = self.devices.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(worker) = map.get(pnp) {
            if !worker.is_dead() {
                return Ok(worker.clone());
            }
            self.may_replace()?;
        }
        let id = pnp.to_string();
        let worker = Arc::new(Worker::spawn("ferrum-portable-device", move || {
            let com = ComGuard::new();
            DeviceState {
                pnp: id,
                streams: HashMap::new(),
                next: 0,
                open: None,
                _com: com,
            }
        })?);
        map.insert(pnp.to_string(), worker.clone());
        Ok(worker)
    }
}

impl PortableBackend for WpdBackend {
    fn devices(&self) -> Result<Vec<RawDevice>, PortError> {
        let found = self
            .manager()?
            .call(IDLE, &CancelToken::default(), enumerate)?;
        // Workers of unplugged devices end (their interfaces are released on their thread).
        self.devices
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|id, _| found.iter().any(|d| &d.id == id));
        Ok(found)
    }

    fn list(
        &self,
        device: &str,
        parent: &str,
        cancel: &CancelToken,
    ) -> Result<Vec<RawObject>, PortError> {
        let parent = parent.to_string();
        let token = cancel.clone();
        self.device(device)?.call(IDLE, cancel, move |state, beat| {
            let result = list(state, &parent, &token, beat);
            state.check(result)
        })
    }

    fn open_read(
        &self,
        device: &str,
        object: &str,
        cancel: &CancelToken,
    ) -> Result<Box<dyn ReadStream>, PortError> {
        let worker = self.device(device)?;
        let object = object.to_string();
        let token = cancel.clone();
        let (slot, chunk) = worker.call(IDLE, cancel, move |state, _| {
            let result = (|| {
                let open = state.open()?;
                let id = wide(&object);
                let mut optimal = 0u32;
                let mut stream: Option<IStream> = None;
                // SAFETY: NUL-terminated id, valid out parameters.
                unsafe {
                    let resources = open.content.Transfer().map_err(map_err)?;
                    resources
                        .GetStream(
                            PCWSTR(id.as_ptr()),
                            &WPD_RESOURCE_DEFAULT,
                            STGM_READ.0,
                            &mut optimal,
                            &mut stream,
                        )
                        .map_err(map_err)?;
                }
                let stream = stream.ok_or(PortError::Unsupported)?;
                if token.is_cancelled() {
                    return Err(PortError::Cancelled);
                }
                Ok((state.keep(stream), optimal.clamp(MIN_CHUNK, MAX_CHUNK)))
            })();
            state.check(result)
        })?;
        Ok(Box::new(WpdRead {
            worker,
            slot,
            chunk: chunk as usize,
        }))
    }

    fn create_file(
        &self,
        device: &str,
        parent: &str,
        name: &str,
        size: u64,
        cancel: &CancelToken,
    ) -> Result<Box<dyn WriteStream>, PortError> {
        let worker = self.device(device)?;
        let (parent, name) = (parent.to_string(), name.to_string());
        let token = cancel.clone();
        let (slot, chunk) = worker.call(IDLE, cancel, move |state, _| {
            let result = (|| {
                let values = new_object(&parent, &name, &WPD_CONTENT_TYPE_GENERIC_FILE)?;
                // SAFETY: the key outlives the call.
                unsafe { values.SetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE, size) }
                    .map_err(map_err)?;
                let open = state.open()?;
                let mut stream: Option<IStream> = None;
                let mut optimal = 0u32;
                let mut cookie = PWSTR::null();
                // SAFETY: valid out parameters; the cookie string is freed by `take_string`.
                let created = unsafe {
                    open.content.CreateObjectWithPropertiesAndData(
                        &values,
                        &mut stream,
                        &mut optimal,
                        &mut cookie,
                    )
                };
                take_string(cookie);
                created.map_err(map_err)?;
                let stream = stream.ok_or(PortError::Unsupported)?;
                // The caller gave up while the device was busy: nobody will finish this one.
                if token.is_cancelled() {
                    cancel_stream(&stream);
                    return Err(PortError::Cancelled);
                }
                Ok((state.keep(stream), optimal.clamp(MIN_CHUNK, MAX_CHUNK)))
            })();
            state.check(result)
        })?;
        Ok(Box::new(WpdWrite {
            worker,
            slot,
            chunk: chunk as usize,
            done: false,
        }))
    }

    fn create_folder(
        &self,
        device: &str,
        parent: &str,
        name: &str,
        cancel: &CancelToken,
    ) -> Result<String, PortError> {
        let (parent, name) = (parent.to_string(), name.to_string());
        self.device(device)?.call(IDLE, cancel, move |state, _| {
            let result = (|| {
                let values = new_object(&parent, &name, &WPD_CONTENT_TYPE_FOLDER)?;
                let open = state.open()?;
                let mut id = PWSTR::null();
                // SAFETY: valid out parameter; the string is freed by `take_string`.
                let created = unsafe {
                    open.content
                        .CreateObjectWithPropertiesOnly(&values, &mut id)
                };
                let id = take_string(id);
                created.map_err(map_err)?;
                if id.is_empty() || id.len() > MAX_ID_UNITS {
                    return Err(PortError::Unsupported);
                }
                Ok(id)
            })();
            state.check(result)
        })
    }

    fn delete_created(&self, device: &str, object: &str) -> Result<(), PortError> {
        let object = object.to_string();
        self.device(device)?
            .call(IDLE, &CancelToken::default(), move |state, _| {
                let result = (|| {
                    let ids: IPortableDevicePropVariantCollection =
                        create(&PortableDevicePropVariantCollection)?;
                    let value = string_variant(&object)?;
                    let open = state.open()?;
                    // SAFETY: the collection copies the value; no result collection is asked
                    // for; PORTABLE_DEVICE_DELETE_NO_RECURSION (0) never removes a tree.
                    unsafe {
                        ids.Add(&value).map_err(map_err)?;
                        open.content
                            .Delete(0, &ids, std::ptr::null_mut())
                            .map_err(map_err)
                    }
                })();
                state.check(result)
            })
    }
}

struct WpdRead {
    worker: Device,
    slot: u64,
    chunk: usize,
}

impl ReadStream for WpdRead {
    fn read(&mut self, buf: &mut [u8], cancel: &CancelToken) -> Result<usize, PortError> {
        let slot = self.slot;
        let want = buf.len().min(self.chunk);
        let data = self.worker.call(IDLE, cancel, move |state, _| {
            let result = (|| {
                let stream = state.streams.get(&slot).ok_or(PortError::Disconnected)?;
                let mut data = vec![0u8; want];
                let mut got = 0u32;
                // SAFETY: `data` holds `want` bytes.
                let hr =
                    unsafe { stream.Read(data.as_mut_ptr().cast(), want as u32, Some(&mut got)) };
                if hr.is_err() {
                    return Err(map_hresult(hr));
                }
                data.truncate((got as usize).min(want));
                Ok(data)
            })();
            state.check(result)
        })?;
        buf[..data.len()].copy_from_slice(&data);
        Ok(data.len())
    }
}

impl Drop for WpdRead {
    fn drop(&mut self) {
        let slot = self.slot;
        self.worker.post(move |state| {
            state.streams.remove(&slot);
        });
    }
}

struct WpdWrite {
    worker: Device,
    slot: u64,
    chunk: usize,
    done: bool,
}

impl WriteStream for WpdWrite {
    fn chunk_size(&self) -> usize {
        self.chunk
    }

    fn write(&mut self, data: &[u8], cancel: &CancelToken) -> Result<(), PortError> {
        let slot = self.slot;
        let data = data.to_vec();
        self.worker.call(IDLE, cancel, move |state, beat| {
            let result = (|| {
                let stream = state.streams.get(&slot).ok_or(PortError::Disconnected)?;
                let mut rest = data.as_slice();
                while !rest.is_empty() {
                    let mut written = 0u32;
                    // SAFETY: `rest` holds `rest.len()` readable bytes (at most one chunk).
                    let hr = unsafe {
                        stream.Write(rest.as_ptr().cast(), rest.len() as u32, Some(&mut written))
                    };
                    if hr.is_err() {
                        return Err(map_hresult(hr));
                    }
                    if written == 0 {
                        return Err(PortError::Other(
                            "The device stopped accepting data".to_string(),
                        ));
                    }
                    rest = &rest[(written as usize).min(rest.len())..];
                    beat.tick();
                }
                Ok(())
            })();
            state.check(result)
        })
    }

    fn commit(&mut self, cancel: &CancelToken) -> Result<(), PortError> {
        let slot = self.slot;
        self.worker.call(COMMIT_IDLE, cancel, move |state, _| {
            let result = (|| {
                let stream = state.streams.get(&slot).ok_or(PortError::Disconnected)?;
                // SAFETY: on the thread that owns the stream.
                unsafe { stream.Commit(STGC_DEFAULT) }.map_err(map_err)?;
                state.streams.remove(&slot);
                Ok(())
            })();
            state.check(result)
        })?;
        self.done = true;
        Ok(())
    }

    fn abort(&mut self) {
        if std::mem::replace(&mut self.done, true) {
            return;
        }
        let slot = self.slot;
        // Queued, never waited for: a hung device must not hang the caller again.
        self.worker.post(move |state| {
            if let Some(stream) = state.streams.remove(&slot) {
                cancel_stream(&stream);
            }
        });
    }
}

impl Drop for WpdWrite {
    fn drop(&mut self) {
        self.abort();
    }
}
