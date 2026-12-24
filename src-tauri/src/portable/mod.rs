//! FER-605: portable devices (phones and cameras over MTP/PTP, through Windows Portable Devices).
//!
//! Design: `docs/design/fer605-portable-devices.md`. A device is its own location type
//! (`mtp:\\<device>\...`, [`location`]); only the `portable_*` commands accept it, and every
//! other command refuses it ([`guard`], `domain::validate_path`).
//!
//! Everything a device says is untrusted: names are sanitised and made unique ([`names`]), sizes,
//! dates, counts, string lengths and depth are bounded here, whatever the backend returns. The
//! webview refers to rows by opaque ids; the WPD object ids stay in [`Portable`].

pub mod commands;
pub mod location;
pub mod names;
pub mod notify;
pub mod transfer;
pub mod worker;
#[cfg(windows)]
mod wpd;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use crate::domain::{ErrorCode, FsError};
use crate::ops::CancelToken;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

/// Folders below a device (storage included).
pub const MAX_DEPTH: usize = 32;
/// Entries listed from one folder.
pub const MAX_ITEMS: usize = 100_000;
/// Objects the registry remembers over all devices; beyond it the registry starts over.
const MAX_NODES: usize = 500_000;
pub const MAX_DEVICES: usize = 32;
/// A name in UTF-16 units; leaves room for " (n)" below NTFS' 255.
pub const MAX_NAME_UNITS: usize = 200;
const MAX_DEVICE_NAME_CHARS: usize = 80;
/// Longest device / object id accepted from the driver.
pub const MAX_ID_UNITS: usize = 1024;
/// 9999-12-31, in milliseconds since 1970.
const MAX_DATE_MS: i64 = 253_402_300_799_000;
/// WPD's id of the device object, the parent of its storages.
pub const ROOT_OBJECT: &str = "DEVICE";
pub const DISCONNECTED: &str = "Device disconnected";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortError {
    Disconnected,
    Timeout,
    Cancelled,
    NotFound,
    Busy,
    AccessDenied,
    Full,
    Unsupported,
    /// NOT_READY / GEN_FAILURE (HRESULT inside): one object may fail like this while the device
    /// stays; [`Portable::explain`] checks the device list before calling it a disconnect.
    Unavailable(u32),
    /// Aborted by the driver, not by the user.
    Aborted(u32),
    /// Write access was refused when the device was opened.
    ReadOnly,
    /// The connection was reset since the object ids in hand were read.
    Reset,
    Other(String),
}

/// Text of [`PortError::Reset`]; it ends a running job like a disconnect does.
pub const RESET: &str = "The device connection was reset. Refresh and try again.";

/// The one place that reads device HRESULTs.
pub fn map_hresult(code: u32) -> PortError {
    let is = |list: &[u32]| list.iter().any(|c| code == 0x8007_0000 | c);
    // DEVICE_NOT_CONNECTED, NO_SUCH_DEVICE, DEVICE_REMOVED.
    if is(&[1167, 433, 1617]) {
        PortError::Disconnected
    // NOT_READY, GEN_FAILURE.
    } else if is(&[21, 31]) {
        PortError::Unavailable(code)
    } else if is(&[121, 1460]) {
        PortError::Timeout
    // OPERATION_ABORTED, CANCELLED: by the driver. Our own cancel is seen on the token.
    } else if is(&[995, 1223]) {
        PortError::Aborted(code)
    // 0x80042009: the MTP "invalid object handle" answer, an object that is gone.
    } else if is(&[2, 3, 1168]) || code == 0x8004_2009 {
        PortError::NotFound
    } else if is(&[170]) {
        PortError::Busy
    } else if is(&[5]) {
        PortError::AccessDenied
    // DISK_FULL, HANDLE_DISK_FULL or STG_E_MEDIUMFULL.
    } else if is(&[39, 112]) || code == 0x8003_0070 {
        PortError::Full
    // E_NOTIMPL, ERROR_NOT_SUPPORTED.
    } else if code == 0x8000_4001 || is(&[50]) {
        PortError::Unsupported
    } else {
        PortError::Other(format!("Device error 0x{code:08X}"))
    }
}

/// Whether an object whose properties could not be read is missing from a listing. One that
/// vanished since it was enumerated is not.
pub fn counts_as_gap(error: &PortError) -> bool {
    !matches!(error, PortError::NotFound)
}

/// Text of [`PortError::Full`]; it ends a running upload.
pub const FULL: &str = "The device storage is full";

/// A busy device usually answers a moment later. Sleeps, so never called on a device thread.
pub fn retry_busy<T>(
    cancel: &CancelToken,
    mut attempt: impl FnMut() -> Result<T, PortError>,
) -> Result<T, PortError> {
    for wait in [100, 200, 400] {
        match attempt() {
            Err(PortError::Busy) if !cancel.is_cancelled() => {
                std::thread::sleep(std::time::Duration::from_millis(wait));
            }
            other => return other,
        }
    }
    attempt()
}

impl From<PortError> for FsError {
    fn from(e: PortError) -> Self {
        let (code, message) = match e {
            PortError::Disconnected => (ErrorCode::Io, DISCONNECTED.to_string()),
            PortError::Timeout => (
                ErrorCode::Io,
                "The device did not respond. Unlock it or reconnect it.".to_string(),
            ),
            PortError::Cancelled => (ErrorCode::Cancelled, "cancelled".to_string()),
            PortError::NotFound => (
                ErrorCode::NotFound,
                "This item is no longer on the device".to_string(),
            ),
            PortError::Busy => (ErrorCode::Busy, "The device is busy".to_string()),
            PortError::AccessDenied => (
                ErrorCode::PermissionDenied,
                "The device refused access. Unlock it and allow file transfer.".to_string(),
            ),
            PortError::Full => (ErrorCode::Io, FULL.to_string()),
            PortError::Unsupported => (
                ErrorCode::Unsupported,
                "The device does not support this".to_string(),
            ),
            PortError::Unavailable(code) => (
                ErrorCode::Io,
                format!("The device could not complete this (error 0x{code:08X})"),
            ),
            PortError::Aborted(code) => (
                ErrorCode::Io,
                format!("The device aborted the transfer (error 0x{code:08X})"),
            ),
            PortError::ReadOnly => (
                ErrorCode::PermissionDenied,
                "The device is read-only: it refused write access".to_string(),
            ),
            PortError::Reset => (ErrorCode::Io, RESET.to_string()),
            PortError::Other(message) => (ErrorCode::Io, message),
        };
        FsError::new(code, message)
    }
}

/// A device as the driver reports it. `id` is the PnP id: it never leaves the backend.
#[derive(Debug, Clone)]
pub struct RawDevice {
    pub id: String,
    pub name: String,
}

/// An object as the driver reports it.
#[derive(Debug, Clone)]
pub struct RawObject {
    pub id: String,
    pub name: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    /// Milliseconds since 1970; 0 = unknown.
    pub modified_ms: i64,
}

/// One folder as the driver reports it. A listing that lost entries says so.
#[derive(Debug, Default)]
pub struct Listing {
    pub objects: Vec<RawObject>,
    /// Entries that could not be read.
    pub skipped: u64,
    /// Cut off at [`MAX_ITEMS`].
    pub truncated: bool,
}

pub trait ReadStream {
    /// 0 = end of the object.
    fn read(&mut self, buf: &mut [u8], cancel: &CancelToken) -> Result<usize, PortError>;
}

pub trait WriteStream {
    /// The transfer size the device prefers.
    fn chunk_size(&self) -> usize;
    fn write(&mut self, data: &[u8], cancel: &CancelToken) -> Result<(), PortError>;
    fn commit(&mut self, cancel: &CancelToken) -> Result<(), PortError>;
    /// Cancel the transfer. Best effort, never blocks for long.
    fn abort(&mut self);
}

/// The device side. Implemented by WPD and by the in-memory mock of the tests. `device` is the
/// PnP id of [`RawDevice`], objects are WPD object ids.
pub trait PortableBackend: Send + Sync {
    fn devices(&self) -> Result<Vec<RawDevice>, PortError>;
    fn list(&self, device: &str, parent: &str, cancel: &CancelToken) -> Result<Listing, PortError>;
    fn open_read(
        &self,
        device: &str,
        object: &str,
        cancel: &CancelToken,
    ) -> Result<Box<dyn ReadStream>, PortError>;
    fn create_file(
        &self,
        device: &str,
        parent: &str,
        name: &str,
        size: u64,
        cancel: &CancelToken,
    ) -> Result<Box<dyn WriteStream>, PortError>;
    fn create_folder(
        &self,
        device: &str,
        parent: &str,
        name: &str,
        cancel: &CancelToken,
    ) -> Result<String, PortError>;
    /// Grows whenever the connection to the device was dropped or replaced: object ids read
    /// before that must not be used again.
    fn generation(&self, device: &str) -> u64;
    /// The device was removed: drop its connection.
    fn forget(&self, device: &str);
}

/// One registered row of a device listing.
#[derive(Debug, Clone)]
pub struct Node {
    /// Opaque id the webview uses.
    pub id: String,
    /// Device token.
    pub device: String,
    pub object: String,
    /// Sanitised, unique within its folder.
    pub name: String,
    /// The device's own name, bounded; only compared and checked, never used as a path.
    pub raw_name: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified_ms: i64,
    /// Object id of the folder it was listed in.
    pub parent: String,
    /// Connection generation the object id belongs to.
    pub generation: u64,
}

/// A registered listing.
#[derive(Debug, Default)]
pub struct Rows {
    pub nodes: Vec<Node>,
    pub skipped: u64,
    pub truncated: bool,
    pub generation: u64,
}

impl Rows {
    pub fn incomplete(&self) -> bool {
        self.skipped > 0 || self.truncated
    }
}

/// Why a folder is not complete, for a user.
pub fn incomplete_message(skipped: u64, truncated: bool) -> String {
    let mut parts = Vec::new();
    if skipped > 0 {
        parts.push(format!("{skipped} item(s) on the device could not be read"));
    }
    if truncated {
        parts.push(format!("only the first {MAX_ITEMS} items are listed"));
    }
    parts.join("; ")
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDto {
    /// The token of the `mtp:` location.
    pub id: String,
    pub name: String,
    pub path: String,
}

/// A folder that a location resolved to.
#[derive(Debug, Clone)]
pub struct Folder {
    /// Device token and PnP id.
    pub device: String,
    pub pnp: String,
    pub object: String,
    /// The device itself: it holds storages only and takes no files.
    pub is_device_root: bool,
    pub generation: u64,
}

#[derive(Default)]
struct Registry {
    /// token -> PnP id.
    devices: HashMap<String, String>,
    nodes: HashMap<String, Node>,
    /// (token, parent object) -> node ids in listing order.
    children: HashMap<(String, String), Vec<String>>,
    /// (token, parent object) -> (skipped, truncated) of listings that lost entries.
    incomplete: HashMap<(String, String), (u64, bool)>,
    /// Removal events per token.
    removals: HashMap<String, u64>,
    /// Generation the cached nodes of a token belong to.
    seen: HashMap<String, u64>,
    seq: u64,
}

impl Registry {
    fn drop_device(&mut self, token: &str) {
        self.nodes.retain(|_, n| n.device != token);
        self.children.retain(|k, _| k.0 != token);
        self.incomplete.retain(|k, _| k.0 != token);
    }
}

pub struct Portable {
    backend: Arc<dyn PortableBackend>,
    registry: Mutex<Registry>,
}

/// Stable for one device across restarts, and says nothing about it (PnP ids hold serial
/// numbers).
fn token_of(pnp: &str) -> String {
    let hash = Sha256::digest(pnp.to_lowercase().as_bytes());
    format!("d{}", hex::encode(&hash[..6]))
}

/// A friendly name for display: bounded, one line, nothing invisible.
fn device_name(raw: &str) -> String {
    let name: String = raw
        .chars()
        .filter(|c| !names::is_hidden_char(*c))
        .take(MAX_DEVICE_NAME_CHARS)
        .collect();
    match name.trim() {
        "" => "Portable device".to_string(),
        trimmed => trimmed.to_string(),
    }
}

impl Portable {
    pub fn new(backend: Arc<dyn PortableBackend>) -> Self {
        Self {
            backend,
            registry: Mutex::default(),
        }
    }

    pub fn backend(&self) -> &dyn PortableBackend {
        self.backend.as_ref()
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn devices(&self) -> Result<Vec<DeviceDto>, PortError> {
        let mut found = self.backend.devices()?;
        found.truncate(MAX_DEVICES);
        found.retain(|d| !d.id.is_empty() && d.id.len() <= MAX_ID_UNITS);
        let mut registry = self.registry();
        registry.devices = found
            .iter()
            .map(|d| (token_of(&d.id), d.id.clone()))
            .collect();
        let present: HashSet<String> = registry.devices.keys().cloned().collect();
        registry.nodes.retain(|_, n| present.contains(&n.device));
        registry.children.retain(|k, _| present.contains(&k.0));
        registry.incomplete.retain(|k, _| present.contains(&k.0));
        Ok(found
            .iter()
            .map(|d| {
                let id = token_of(&d.id);
                DeviceDto {
                    path: location::root_of(&id),
                    name: device_name(&d.name),
                    id,
                }
            })
            .collect())
    }

    /// PnP id of a token; asks the driver once when the token is not known yet.
    pub fn pnp(&self, token: &str) -> Result<String, PortError> {
        if let Some(id) = self.registry().devices.get(token) {
            return Ok(id.clone());
        }
        self.devices()?;
        self.registry()
            .devices
            .get(token)
            .cloned()
            .ok_or(PortError::Disconnected)
    }

    /// A failure of a device that is no longer there is "Device disconnected", whatever the
    /// driver called it.
    pub fn explain(&self, token: &str, error: PortError) -> PortError {
        if matches!(error, PortError::Cancelled | PortError::Disconnected) {
            return error;
        }
        match self.devices() {
            Ok(list) if !list.iter().any(|d| d.id == token) => PortError::Disconnected,
            _ => error,
        }
    }

    /// Current connection generation of a device; drops cached nodes of an older one.
    pub fn generation(&self, token: &str, pnp: &str) -> u64 {
        let backend = self.backend.generation(pnp);
        let mut registry = self.registry();
        let now = backend + registry.removals.get(token).copied().unwrap_or(0);
        if registry.seen.insert(token.to_string(), now) != Some(now) {
            registry.drop_device(token);
        }
        now
    }

    /// Refuse object ids read before the connection was reset.
    pub fn check(&self, token: &str, generation: u64) -> Result<(), PortError> {
        let pnp = self.pnp(token)?;
        if self.generation(token, &pnp) == generation {
            Ok(())
        } else {
            Err(PortError::Reset)
        }
    }

    /// A removal event: nothing cached about that device (or any, when unknown) stays usable.
    pub fn forget(&self, pnp: Option<&str>) {
        let gone: Vec<(String, String)> = {
            let mut registry = self.registry();
            let tokens: Vec<String> = match pnp {
                Some(pnp) => vec![token_of(pnp)],
                None => registry.devices.keys().cloned().collect(),
            };
            tokens
                .into_iter()
                .map(|token| {
                    *registry.removals.entry(token.clone()).or_default() += 1;
                    registry.drop_device(&token);
                    let id = registry.devices.get(&token).cloned().unwrap_or_default();
                    (token, id)
                })
                .collect()
        };
        for (_, id) in gone {
            self.backend.forget(if id.is_empty() {
                pnp.unwrap_or_default()
            } else {
                &id
            });
        }
    }

    /// The `mtp:` path of a registered folder object, for messages.
    pub fn path_of(&self, token: &str, object: &str) -> String {
        let registry = self.registry();
        let mut names = Vec::new();
        let mut at = object;
        while at != ROOT_OBJECT && names.len() <= MAX_DEPTH {
            let Some(node) = registry
                .nodes
                .values()
                .find(|n| n.device == token && n.object == at)
            else {
                break;
            };
            names.push(node.name.as_str());
            at = &node.parent;
        }
        names
            .iter()
            .rev()
            .fold(location::root_of(token), |path, name| {
                location::join(&path, name)
            })
    }

    pub fn node(&self, id: &str) -> Option<Node> {
        let node = self.registry().nodes.get(id).cloned()?;
        self.check(&node.device, node.generation).ok()?;
        Some(node)
    }

    /// What the listing a node came from lost, if anything.
    pub fn listing_gap(&self, token: &str, parent: &str) -> Option<(u64, bool)> {
        self.registry()
            .incomplete
            .get(&(token.to_string(), parent.to_string()))
            .copied()
    }

    /// List one folder and register its rows. An object keeps the name it had in an earlier
    /// listing, so a path stays on the same object while the device is connected.
    pub fn list_folder(
        &self,
        token: &str,
        parent: &str,
        cancel: &CancelToken,
    ) -> Result<Rows, PortError> {
        let pnp = self.pnp(token)?;
        let generation = self.generation(token, &pnp);
        let listing = retry_busy(cancel, || self.backend.list(&pnp, parent, cancel))
            .map_err(|e| self.explain(token, e))?;
        if self.generation(token, &pnp) != generation {
            return Err(PortError::Reset);
        }
        let Listing {
            objects: mut found,
            mut skipped,
            mut truncated,
        } = listing;
        if found.len() > MAX_ITEMS {
            found.truncate(MAX_ITEMS);
            truncated = true;
        }
        let mut seen = HashSet::new();
        found.retain(|o| {
            if o.id.is_empty() || o.id.len() > MAX_ID_UNITS {
                skipped += 1;
                return false;
            }
            o.id != ROOT_OBJECT
                && o.id != parent
                && seen.insert(o.id.clone())
                // The device itself holds storages (folders) only.
                && (parent != ROOT_OBJECT || o.is_dir)
        });
        let mut registry = self.registry();
        if registry.nodes.len() + found.len() > MAX_NODES {
            registry.nodes.clear();
            registry.children.clear();
            registry.incomplete.clear();
        }
        let key = (token.to_string(), parent.to_string());
        let before: HashMap<String, Node> = registry
            .children
            .remove(&key)
            .unwrap_or_default()
            .iter()
            .filter_map(|id| registry.nodes.remove(id))
            .map(|n| (n.object.clone(), n))
            .collect();
        // Names of the objects that are still there are taken first.
        let mut taken: HashSet<String> = found
            .iter()
            .filter_map(|o| before.get(&o.id))
            .map(|n| names::key(&n.name))
            .collect();
        let mut nodes = Vec::with_capacity(found.len());
        for object in found {
            let raw_name: String = object.name.chars().take(MAX_NAME_UNITS * 2).collect();
            let old = before.get(&object.id);
            let (id, name) = match old {
                Some(n) if n.raw_name == raw_name => (n.id.clone(), n.name.clone()),
                _ => {
                    registry.seq += 1;
                    let name = names::unique(&names::sanitise(&object.name), &mut taken);
                    (format!("o{}", registry.seq), name)
                }
            };
            nodes.push(Node {
                id,
                device: token.to_string(),
                object: object.id,
                name,
                raw_name,
                is_dir: object.is_dir,
                size: object.size,
                parent: parent.to_string(),
                generation,
                modified_ms: if (0..=MAX_DATE_MS).contains(&object.modified_ms) {
                    object.modified_ms
                } else {
                    0
                },
            });
        }
        let ids = nodes.iter().map(|n| n.id.clone()).collect();
        for node in &nodes {
            registry.nodes.insert(node.id.clone(), node.clone());
        }
        if skipped > 0 || truncated {
            registry
                .incomplete
                .insert(key.clone(), (skipped, truncated));
        } else {
            registry.incomplete.remove(&key);
        }
        registry.children.insert(key, ids);
        Ok(Rows {
            nodes,
            skipped,
            truncated,
            generation,
        })
    }

    fn known_child(&self, token: &str, parent: &str, name: &str) -> Option<Node> {
        let registry = self.registry();
        let wanted = names::key(name);
        registry
            .children
            .get(&(token.to_string(), parent.to_string()))?
            .iter()
            .filter_map(|id| registry.nodes.get(id))
            .find(|n| names::key(&n.name) == wanted)
            .cloned()
    }

    /// Walk a location down to its folder.
    pub fn folder(&self, path: &str, cancel: &CancelToken) -> Result<Folder, PortError> {
        let loc = location::parse(path)
            .ok_or_else(|| PortError::Other("Not a device folder".to_string()))?;
        let pnp = self.pnp(&loc.device)?;
        // Also drops whatever an older connection left in the cache.
        let generation = self.generation(&loc.device, &pnp);
        let mut object = ROOT_OBJECT.to_string();
        for segment in &loc.segments {
            let node = match self.known_child(&loc.device, &object, segment) {
                Some(node) => node,
                None => {
                    self.list_folder(&loc.device, &object, cancel)?;
                    self.known_child(&loc.device, &object, segment)
                        .ok_or(PortError::NotFound)?
                }
            };
            if !node.is_dir {
                return Err(PortError::NotFound);
            }
            object = node.object;
        }
        self.check(&loc.device, generation)?;
        Ok(Folder {
            device: loc.device,
            pnp,
            object,
            is_device_root: loc.segments.is_empty(),
            generation,
        })
    }
}

/// True when this invoke must be refused: a command that is not `portable_*` was handed an `mtp:`
/// location somewhere in its arguments. `save_prefs` is exempt: the saved session holds the tab
/// paths, which are only ever opened again through `portable_list`.
pub fn refuses(command: &str, args: &serde_json::Value) -> bool {
    fn mentions(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::String(s) => {
                location::is_portable(s)
                    && matches!(s.trim_start().as_bytes().get(4), Some(b'\\' | b'/'))
            }
            serde_json::Value::Array(items) => items.iter().any(mentions),
            serde_json::Value::Object(map) => map.values().any(mentions),
            _ => false,
        }
    }
    !command.starts_with("portable_") && command != "save_prefs" && mentions(args)
}

/// Wraps the invoke handler so that every existing and future command fails closed on a device
/// location, before any of its code runs.
pub fn guard<R: tauri::Runtime>(
    handler: impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if let tauri::ipc::InvokeBody::Json(args) = invoke.message.payload()
            && refuses(invoke.message.command(), args)
        {
            invoke.resolver.reject(FsError::new(
                ErrorCode::InvalidPath,
                "This is not available for a portable device",
            ));
            return true;
        }
        handler(invoke)
    }
}

/// The state Tauri manages.
pub fn system() -> Arc<Portable> {
    #[cfg(windows)]
    let backend: Arc<dyn PortableBackend> = Arc::new(wpd::WpdBackend::default());
    #[cfg(not(windows))]
    let backend: Arc<dyn PortableBackend> = Arc::new(NoDevices);
    Arc::new(Portable::new(backend))
}

#[cfg(not(windows))]
struct NoDevices;

#[cfg(not(windows))]
impl PortableBackend for NoDevices {
    fn devices(&self) -> Result<Vec<RawDevice>, PortError> {
        Ok(Vec::new())
    }
    fn list(&self, _: &str, _: &str, _: &CancelToken) -> Result<Listing, PortError> {
        Err(PortError::Unsupported)
    }
    fn open_read(
        &self,
        _: &str,
        _: &str,
        _: &CancelToken,
    ) -> Result<Box<dyn ReadStream>, PortError> {
        Err(PortError::Unsupported)
    }
    fn create_file(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: u64,
        _: &CancelToken,
    ) -> Result<Box<dyn WriteStream>, PortError> {
        Err(PortError::Unsupported)
    }
    fn create_folder(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &CancelToken,
    ) -> Result<String, PortError> {
        Err(PortError::Unsupported)
    }
    fn generation(&self, _: &str) -> u64 {
        0
    }
    fn forget(&self, _: &str) {}
}
