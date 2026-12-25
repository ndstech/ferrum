//! FER-606: ZIP entries compressed on worker threads, written by one writer in source order.
//!
//! A worker turns one small file into a complete one-entry ZIP in memory, using the same `zip`
//! crate calls and options as the sequential path. The writer appends it with
//! `ZipWriter::merge_archive`, which copies the local header, extra fields and compressed bytes
//! verbatim and only shifts the offset. The output is therefore byte-identical to the sequential
//! one, whatever the thread count.
//!
//! Not handled here (the caller streams these itself, as before): folders, files above
//! `small_limit`, files that grew after they were measured, and everything past the 4 GiB
//! offset, where an entry needs ZIP64 fields that a merged one-entry archive does not carry.

use super::{SourceEntry, options_for_entry, read_err, write_err, zip_err};
use crate::archive_contract::{ArchiveError, ArchiveErrorCode};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::Scope;
use std::time::Duration;

/// Files up to this size are compressed by the workers; larger ones are streamed by the writer.
pub(super) const SMALL_LIMIT: u64 = 16 * 1024 * 1024;
/// Upper bound on compressed output held in memory, over all entries in flight.
pub(super) const MEMORY_BUDGET: u64 = 256 * 1024 * 1024;
/// Highest offset an entry written by a worker may end at.
pub(super) const OFFSET_LIMIT: u64 = u32::MAX as u64 - 64 * 1024;

/// How often the waiting writer reports progress and looks for a cancel.
const WAIT_SLICE: Duration = Duration::from_millis(25);
/// Queued entries per worker (bounds the queue for folders full of tiny files).
const QUEUE_PER_WORKER: usize = 8;

/// Opens a source file; tests substitute readers that fail, grow or shrink.
pub(super) type Opener<'a> = &'a (dyn Fn(&Path) -> std::io::Result<Box<dyn Read>> + Send + Sync);

pub(super) fn open_file(path: &Path) -> std::io::Result<Box<dyn Read>> {
    Ok(Box::new(File::open(path)?))
}

#[derive(Clone, Copy)]
pub(super) struct Config<'a> {
    /// Worker threads; 0 or 1 keeps everything on the writer thread.
    pub(super) threads: usize,
    pub(super) small_limit: u64,
    pub(super) memory_budget: u64,
    pub(super) offset_limit: u64,
    pub(super) open: Opener<'a>,
}

impl Config<'_> {
    pub(super) fn with_threads(threads: usize) -> Config<'static> {
        Config {
            threads,
            small_limit: SMALL_LIMIT,
            memory_budget: MEMORY_BUDGET,
            offset_limit: OFFSET_LIMIT,
            open: &open_file,
        }
    }
}

/// Memory one entry may hold: its worst-case compressed size plus headers and name. The fastest
/// deflate level uses fixed Huffman codes, which can grow random bytes by up to one eighth.
pub(super) fn cost(len: u64, name_len: usize) -> u64 {
    len + len / 8 + 2 * name_len as u64 + 1024
}

/// Position of the archive being written, without extra seeks or flushes.
pub(super) struct Tracked<W> {
    inner: W,
    position: std::rc::Rc<std::cell::Cell<u64>>,
}

impl<W> Tracked<W> {
    pub(super) fn new(inner: W) -> (Self, std::rc::Rc<std::cell::Cell<u64>>) {
        let position = std::rc::Rc::new(std::cell::Cell::new(0));
        (
            Self {
                inner,
                position: position.clone(),
            },
            position,
        )
    }
}

impl<W: Write> Write for Tracked<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.position.set(self.position.get() + n as u64);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl<W: Seek> Seek for Tracked<W> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let at = self.inner.seek(pos)?;
        self.position.set(at);
        Ok(at)
    }

    fn stream_position(&mut self) -> std::io::Result<u64> {
        self.inner.stream_position()
    }
}

struct Job {
    path: PathBuf,
    name: String,
    len: u64,
    capacity: usize,
    reply: SyncSender<Result<Compressed, ArchiveError>>,
}

pub(super) enum Compressed {
    /// A complete one-entry archive and the number of source bytes in it.
    Ready { zip: Vec<u8>, read: u64 },
    /// The file holds more than was measured (and reserved): the writer streams it instead.
    Grown,
}

fn cancelled() -> ArchiveError {
    ArchiveError::new(ArchiveErrorCode::Cancelled, "archive create cancelled")
}

fn compress(
    job: &Job,
    options: &zip::write::FullFileOptions<'static, 'static>,
    open: Opener<'_>,
    stop: &AtomicBool,
) -> Result<Compressed, ArchiveError> {
    if stop.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    let mut src = open(&job.path).map_err(|e| read_err(e, &job.path))?;
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(job.capacity)));
    writer
        .start_file(
            job.name.as_str(),
            options_for_entry(options.clone(), &job.path),
        )
        .map_err(|e| zip_err(e, "ZIP entry start"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut read = 0u64;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        let n = src.read(&mut buf).map_err(|e| read_err(e, &job.path))?;
        if n == 0 {
            break;
        }
        read += n as u64;
        if read > job.len {
            return Ok(Compressed::Grown);
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| write_err(e, "ZIP write"))?;
    }
    let zip = writer
        .finish()
        .map_err(|e| zip_err(e, "ZIP entry finish"))?
        .into_inner();
    Ok(Compressed::Ready { zip, read })
}

struct Pending {
    index: usize,
    cost: u64,
    reply: Receiver<Result<Compressed, ArchiveError>>,
}

/// The writer's side of the workers. Dropping it stops them.
pub(super) struct Pool {
    jobs: Option<Sender<Job>>,
    stop: Arc<AtomicBool>,
    pending: VecDeque<Pending>,
    /// First entry not looked at yet.
    next: usize,
    in_flight: u64,
    peak_in_flight: u64,
    max_queued: usize,
    small_limit: u64,
    memory_budget: u64,
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.jobs = None;
    }
}

impl Pool {
    /// `None` when the job stays on one thread.
    pub(super) fn start<'scope, 'env>(
        scope: &'scope Scope<'scope, 'env>,
        config: Config<'env>,
        options: &zip::write::FullFileOptions<'static, 'static>,
    ) -> Option<Pool> {
        if config.threads < 2 {
            return None;
        }
        let (jobs, queue) = channel::<Job>();
        let queue = Arc::new(Mutex::new(queue));
        let stop = Arc::new(AtomicBool::new(false));
        let mut workers = 0;
        for _ in 0..config.threads {
            let queue = queue.clone();
            let stop = stop.clone();
            let options = options.clone();
            let open = config.open;
            let spawned = std::thread::Builder::new()
                .name("ferrum-zip".into())
                .spawn_scoped(scope, move || {
                    loop {
                        // The lock is held only while taking the next job.
                        let job = match queue.lock() {
                            Ok(queue) => queue.recv(),
                            Err(_) => break,
                        };
                        let Ok(job) = job else { break };
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            compress(&job, &options, open, &stop)
                        }))
                        .unwrap_or_else(|_| {
                            Err(ArchiveError::new(
                                ArchiveErrorCode::Io,
                                format!(
                                    "ZIP compression failed unexpectedly: {}",
                                    job.path.display()
                                ),
                            ))
                        });
                        // The writer may already be gone (cancel or error).
                        let _ = job.reply.send(result);
                    }
                });
            workers += usize::from(spawned.is_ok());
        }
        (workers > 0).then(|| Pool {
            jobs: Some(jobs),
            stop,
            pending: VecDeque::new(),
            next: 0,
            in_flight: 0,
            peak_in_flight: 0,
            max_queued: workers * QUEUE_PER_WORKER,
            small_limit: config.small_limit,
            memory_budget: config.memory_budget,
        })
    }

    /// Queue the entries from `current` on, as far as the memory budget allows.
    /// `lens[i]` is the measured size of file `i`, `None` for folders and unreadable metadata.
    pub(super) fn fill(&mut self, current: usize, files: &[SourceEntry], lens: &[Option<u64>]) {
        self.next = self.next.max(current);
        let Some(jobs) = &self.jobs else { return };
        while self.next < files.len() && self.pending.len() < self.max_queued {
            let entry = &files[self.next];
            if let Some(len) = lens[self.next].filter(|&len| len <= self.small_limit) {
                let cost = cost(len, entry.archive_name.len());
                if cost <= self.memory_budget {
                    if self.in_flight + cost > self.memory_budget {
                        break;
                    }
                    let (reply, receiver) = sync_channel(1);
                    let job = Job {
                        path: entry.disk_path.clone(),
                        name: entry.archive_name.clone(),
                        len,
                        capacity: cost as usize,
                        reply,
                    };
                    if jobs.send(job).is_err() {
                        return;
                    }
                    self.in_flight += cost;
                    self.peak_in_flight = self.peak_in_flight.max(self.in_flight);
                    self.pending.push_back(Pending {
                        index: self.next,
                        cost,
                        reply: receiver,
                    });
                }
            }
            self.next += 1;
        }
    }

    /// The worker's result for entry `index`, or `None` when it was never queued. `tick` runs
    /// while waiting and ends the wait with an error (cancel).
    pub(super) fn take(
        &mut self,
        index: usize,
        tick: &mut dyn FnMut() -> Result<(), ArchiveError>,
    ) -> Result<Option<Compressed>, ArchiveError> {
        if self.pending.front().is_none_or(|p| p.index != index) {
            return Ok(None);
        }
        let Some(pending) = self.pending.pop_front() else {
            return Ok(None);
        };
        let result = loop {
            match pending.reply.recv_timeout(WAIT_SLICE) {
                Ok(result) => break result,
                Err(RecvTimeoutError::Timeout) => tick()?,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(ArchiveError::new(
                        ArchiveErrorCode::Io,
                        "ZIP compression stopped unexpectedly",
                    ));
                }
            }
        };
        // The buffer lives until the caller has written it, which is before the next `fill`.
        self.in_flight -= pending.cost;
        result.map(Some)
    }

    pub(super) fn peak_in_flight(&self) -> u64 {
        self.peak_in_flight
    }
}

/// Append a worker's one-entry archive.
pub(super) fn append<W: Write + Seek>(
    writer: &mut zip::ZipWriter<W>,
    zip_bytes: Vec<u8>,
) -> Result<(), ArchiveError> {
    let entry = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| zip_err(e, "ZIP entry read back"))?;
    writer
        .merge_archive(entry)
        .map_err(|e| zip_err(e, "ZIP write"))
}

#[cfg(test)]
#[path = "archive_zip_parallel_tests.rs"]
mod tests;
