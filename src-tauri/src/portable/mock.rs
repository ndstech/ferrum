//! In-memory device for the tests, with the failures a phone can produce.

use super::{
    Listing, PortError, PortableBackend, ROOT_OBJECT, RawDevice, RawObject, ReadStream,
    WriteStream, counts_as_gap, map_hresult,
};
use crate::ops::CancelToken;
use std::sync::{Arc, Mutex, MutexGuard};

pub const PHONE: &str = r"\\?\usb#vid_0000&pid_0001#serial-secret#{wpd}";
/// Bytes per read / write of the mock.
pub const CHUNK: usize = 4;

#[derive(Debug, Clone)]
pub struct Object {
    pub id: String,
    pub parent: String,
    pub name: String,
    pub is_dir: bool,
    pub data: Vec<u8>,
    /// What the listing says; `data.len()` for a truthful device.
    pub size: Option<u64>,
    pub modified_ms: i64,
}

/// What happens once a transfer has moved this many bytes.
#[derive(Default)]
pub struct Faults {
    pub after_bytes: u64,
    pub unplug: bool,
    pub cancel: Option<CancelToken>,
    pub fail: Option<PortError>,
    /// The connection is reset (once).
    pub reset: bool,
}

#[derive(Default)]
pub struct State {
    pub plugged: bool,
    pub device_name: String,
    pub objects: Vec<Object>,
    pub faults: Faults,
    pub moved: u64,
    /// A device that keeps the half-written object of a cancelled transfer.
    pub keeps_partial: bool,
    /// Objects whose properties cannot be read: left out of listings and counted.
    pub unreadable: Vec<String>,
    /// Objects enumerated but gone when their properties are read.
    pub vanished: Vec<String>,
    /// Unreadable objects can be read again after the next listing.
    pub recovers: bool,
    /// Once a transfer fault has fired, listings take this long (or until cancelled).
    pub slow_after_fault: Option<std::time::Duration>,
    /// Listings are cut off after this many entries.
    pub cut_at: Option<usize>,
    /// Object name -> Win32 code its transfers fail with, the device staying present.
    pub broken: Vec<(String, u32)>,
    /// This many listings answer "busy" first.
    pub busy: u32,
    /// Connection resets, as the backend would report them.
    pub generation: u64,
    faulted: bool,
    next: u32,
}

impl State {
    pub fn add(&mut self, parent: &str, name: &str, data: Option<&[u8]>) -> String {
        self.next += 1;
        let id = format!("w{}", self.next);
        self.objects.push(Object {
            id: id.clone(),
            parent: parent.to_string(),
            name: name.to_string(),
            is_dir: data.is_none(),
            data: data.unwrap_or_default().to_vec(),
            size: data.map(|d| d.len() as u64),
            modified_ms: 1_700_000_000_000,
        });
        id
    }

    pub fn object(&mut self, id: &str) -> &mut Object {
        self.objects
            .iter_mut()
            .find(|o| o.id == id)
            .expect("object")
    }

    pub fn find(&self, parent: &str, name: &str) -> Option<&Object> {
        self.objects
            .iter()
            .find(|o| o.parent == parent && o.name == name)
    }

    fn broken(&self, name: &str) -> Result<(), PortError> {
        match self.broken.iter().find(|(n, _)| n == name) {
            Some((_, code)) => Err(map_hresult(0x8007_0000 | code)),
            None => Ok(()),
        }
    }

    /// Unplug and plug again: the same files under ids that now belong to other objects.
    pub fn reuse_ids(&mut self) {
        let files: Vec<usize> = (0..self.objects.len())
            .filter(|i| !self.objects[*i].is_dir)
            .collect();
        let ids: Vec<String> = files.iter().map(|i| self.objects[*i].id.clone()).collect();
        for (at, i) in files.iter().enumerate() {
            self.objects[*i].id = ids[(at + 1) % ids.len()].clone();
        }
    }

    fn online(&self) -> Result<(), PortError> {
        // A real driver rarely says "disconnected" itself.
        if self.plugged {
            Ok(())
        } else {
            Err(PortError::Other("Device error 0x80004005".to_string()))
        }
    }

    /// Account for `n` bytes and fire the fault that is due.
    fn transfer(&mut self, n: usize) -> Result<(), PortError> {
        self.moved += n as u64;
        if self.moved < self.faults.after_bytes {
            return Ok(());
        }
        if self.slow_after_fault.is_some() {
            self.faulted = true;
        }
        if std::mem::take(&mut self.faults.reset) {
            self.generation += 1;
        }
        if self.faults.unplug {
            self.plugged = false;
        }
        if let Some(cancel) = &self.faults.cancel {
            cancel.cancel();
        }
        if let Some(error) = self.faults.fail.clone() {
            return Err(error);
        }
        self.online()
    }
}

#[derive(Clone)]
pub struct Mock(Arc<Mutex<State>>);

impl Mock {
    /// A plugged phone with one empty storage; returns its object id.
    pub fn new() -> (Mock, String) {
        let mut state = State {
            plugged: true,
            device_name: "Test phone".to_string(),
            ..State::default()
        };
        let storage = state.add(ROOT_OBJECT, "Internal storage", None);
        (Mock(Arc::new(Mutex::new(state))), storage)
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl PortableBackend for Mock {
    fn devices(&self) -> Result<Vec<RawDevice>, PortError> {
        let state = self.lock();
        Ok(if state.plugged {
            vec![RawDevice {
                id: PHONE.to_string(),
                name: state.device_name.clone(),
            }]
        } else {
            Vec::new()
        })
    }

    fn list(
        &self,
        _device: &str,
        parent: &str,
        cancel: &CancelToken,
    ) -> Result<Listing, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::Cancelled);
        }
        if let Some(delay) = {
            let state = self.lock();
            state.slow_after_fault.filter(|_| state.faulted)
        } {
            let started = std::time::Instant::now();
            while started.elapsed() < delay {
                if cancel.is_cancelled() {
                    return Err(PortError::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let mut state = self.lock();
        state.online()?;
        if state.busy > 0 {
            state.busy -= 1;
            return Err(map_hresult(0x8007_0000 | 170));
        }
        let children = || state.objects.iter().filter(|o| o.parent == parent);
        let skipped = children()
            .filter(|o| state.unreadable.contains(&o.id))
            .count() as u64;
        let gone = map_hresult(0x8004_2009);
        let skipped = skipped
            + children()
                .filter(|o| state.vanished.contains(&o.id) && counts_as_gap(&gone))
                .count() as u64;
        let mut objects: Vec<RawObject> = children()
            .filter(|o| !state.unreadable.contains(&o.id) && !state.vanished.contains(&o.id))
            .map(|o| RawObject {
                id: o.id.clone(),
                name: o.name.clone(),
                is_dir: o.is_dir,
                size: if o.is_dir { None } else { o.size },
                modified_ms: o.modified_ms,
            })
            .collect();
        if std::mem::take(&mut state.recovers) {
            state.unreadable.clear();
        }
        let cut = state.cut_at.filter(|n| *n < objects.len());
        if let Some(n) = cut {
            objects.truncate(n);
        }
        Ok(Listing {
            objects,
            skipped,
            truncated: cut.is_some(),
        })
    }

    fn open_read(
        &self,
        _device: &str,
        object: &str,
        _cancel: &CancelToken,
    ) -> Result<Box<dyn ReadStream>, PortError> {
        let state = self.lock();
        state.online()?;
        let found = state
            .objects
            .iter()
            .find(|o| o.id == object)
            .ok_or(PortError::NotFound)?;
        state.broken(&found.name)?;
        let data = found.data.clone();
        Ok(Box::new(Reader {
            mock: self.clone(),
            data,
            at: 0,
        }))
    }

    fn create_file(
        &self,
        _device: &str,
        parent: &str,
        name: &str,
        size: u64,
        _cancel: &CancelToken,
    ) -> Result<Box<dyn WriteStream>, PortError> {
        let mut state = self.lock();
        state.online()?;
        if state.find(parent, name).is_some() {
            return Err(PortError::Other("A duplicate name".to_string()));
        }
        state.broken(name)?;
        let id = state.add(parent, name, Some(&[]));
        Ok(Box::new(Writer {
            mock: self.clone(),
            size,
            id,
            data: Vec::new(),
        }))
    }

    fn create_folder(
        &self,
        _device: &str,
        parent: &str,
        name: &str,
        _cancel: &CancelToken,
    ) -> Result<String, PortError> {
        let mut state = self.lock();
        state.online()?;
        if state.find(parent, name).is_some() {
            return Err(PortError::Other("A duplicate name".to_string()));
        }
        Ok(state.add(parent, name, None))
    }

    fn generation(&self, _device: &str) -> u64 {
        self.lock().generation
    }

    fn forget(&self, _device: &str) {}
}

struct Reader {
    mock: Mock,
    data: Vec<u8>,
    at: usize,
}

impl ReadStream for Reader {
    fn read(&mut self, buf: &mut [u8], _cancel: &CancelToken) -> Result<usize, PortError> {
        let n = CHUNK.min(buf.len()).min(self.data.len() - self.at);
        self.mock.lock().transfer(n)?;
        buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

struct Writer {
    mock: Mock,
    size: u64,
    id: String,
    data: Vec<u8>,
}

impl WriteStream for Writer {
    fn chunk_size(&self) -> usize {
        // Below the engine's floor, so the engine's own clamp is used.
        CHUNK
    }

    fn write(&mut self, data: &[u8], _cancel: &CancelToken) -> Result<(), PortError> {
        self.mock.lock().transfer(data.len())?;
        self.data.extend_from_slice(data);
        Ok(())
    }

    fn commit(&mut self, _cancel: &CancelToken) -> Result<(), PortError> {
        let mut state = self.mock.lock();
        state.online()?;
        assert_eq!(
            self.data.len() as u64,
            self.size,
            "exactly the announced size"
        );
        let object = state.object(&self.id);
        object.data = self.data.clone();
        object.size = Some(self.size);
        Ok(())
    }

    /// Cancelling the stream drops the unfinished object, unless the device is one that keeps it
    /// or cannot be reached.
    fn abort(&mut self) {
        let mut state = self.mock.lock();
        if state.plugged && !state.keeps_partial {
            let id = self.id.clone();
            state.objects.retain(|o| o.id != id);
        }
    }
}
