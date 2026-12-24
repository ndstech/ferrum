//! In-memory device for the tests, with the failures a phone can produce.

use super::{
    PortError, PortableBackend, ROOT_OBJECT, RawDevice, RawObject, ReadStream, WriteStream,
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
}

#[derive(Default)]
pub struct State {
    pub plugged: bool,
    pub device_name: String,
    pub objects: Vec<Object>,
    pub faults: Faults,
    pub moved: u64,
    pub deleted: Vec<String>,
    /// A device that keeps the half-written object of a cancelled transfer.
    pub keeps_partial: bool,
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
    ) -> Result<Vec<RawObject>, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::Cancelled);
        }
        let state = self.lock();
        state.online()?;
        Ok(state
            .objects
            .iter()
            .filter(|o| o.parent == parent)
            .map(|o| RawObject {
                id: o.id.clone(),
                name: o.name.clone(),
                is_dir: o.is_dir,
                size: if o.is_dir { None } else { o.size },
                modified_ms: o.modified_ms,
            })
            .collect())
    }

    fn open_read(
        &self,
        _device: &str,
        object: &str,
        _cancel: &CancelToken,
    ) -> Result<Box<dyn ReadStream>, PortError> {
        let state = self.lock();
        state.online()?;
        let data = state
            .objects
            .iter()
            .find(|o| o.id == object)
            .ok_or(PortError::NotFound)?
            .data
            .clone();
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
        let id = state.keeps_partial.then(|| {
            let id = state.add(parent, name, Some(&[]));
            state.object(&id).size = Some(0);
            id
        });
        Ok(Box::new(Writer {
            mock: self.clone(),
            parent: parent.to_string(),
            name: name.to_string(),
            size,
            partial: id,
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
        Ok(state.add(parent, name, None))
    }

    fn delete_created(&self, _device: &str, object: &str) -> Result<(), PortError> {
        let mut state = self.lock();
        state.online()?;
        state.objects.retain(|o| o.id != object);
        state.deleted.push(object.to_string());
        Ok(())
    }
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
    parent: String,
    name: String,
    size: u64,
    partial: Option<String>,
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
        let id = match self.partial.take() {
            Some(id) => id,
            None => state.add(&self.parent, &self.name, Some(&[])),
        };
        let object = state.object(&id);
        object.data = self.data.clone();
        object.size = Some(self.size);
        Ok(())
    }

    fn abort(&mut self) {}
}
