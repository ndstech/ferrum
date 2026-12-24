//! One dedicated thread per owner of COM objects. Work is queued to it as closures; the state
//! the closures see (the COM interfaces) is created, used and released on that thread only: it
//! is never `Send`, so the compiler keeps it there.
//!
//! The caller waits with an IDLE timeout (the job calls [`Beat::tick`] as it makes progress) and
//! watches its cancel token, so a hung phone never freezes the UI or a queue. A call that timed
//! out marks the worker dead; its thread is left behind (it may be blocked inside the driver for
//! good) and process exit ends it. Nothing ever joins a worker thread.

use super::PortError;
use crate::ops::CancelToken;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// How often a waiting caller looks at its cancel token.
const POLL: Duration = Duration::from_millis(50);

type Job<S> = Box<dyn FnOnce(&mut S) + Send>;

/// Progress signal of the running job.
#[derive(Clone, Default)]
pub struct Beat(Arc<AtomicU64>);

impl Beat {
    pub fn tick(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
    fn value(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

pub struct Worker<S> {
    jobs: Sender<Job<S>>,
    beat: Beat,
    dead: Arc<AtomicBool>,
}

impl<S: 'static> Worker<S> {
    /// `init` runs on the new thread and builds the state there.
    pub fn spawn(name: &str, init: impl FnOnce() -> S + Send + 'static) -> Result<Self, PortError> {
        let (jobs, inbox): (Sender<Job<S>>, Receiver<Job<S>>) = channel();
        std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let mut state = init();
                for job in inbox {
                    job(&mut state);
                }
            })
            .map_err(|e| PortError::Other(format!("Could not start the device thread: {e}")))?;
        Ok(Self {
            jobs,
            beat: Beat::default(),
            dead: Arc::default(),
        })
    }

    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::SeqCst)
    }

    /// Fire and forget (releasing a stream). Never blocks.
    pub fn post(&self, job: impl FnOnce(&mut S) + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    /// Run `job` on the worker thread and wait for its answer.
    pub fn call<R: Send + 'static>(
        &self,
        idle: Duration,
        cancel: &CancelToken,
        job: impl FnOnce(&mut S, &Beat) -> Result<R, PortError> + Send + 'static,
    ) -> Result<R, PortError> {
        if cancel.is_cancelled() {
            return Err(PortError::Cancelled);
        }
        if self.is_dead() {
            return Err(PortError::Timeout);
        }
        let (answer, result) = channel();
        let beat = self.beat.clone();
        let queued_cancel = cancel.clone();
        self.post(move |state| {
            // Cancelled while waiting in the queue: do not start at all.
            let out = if queued_cancel.is_cancelled() {
                Err(PortError::Cancelled)
            } else {
                job(state, &beat)
            };
            // A finished job is progress for the callers queued behind it.
            beat.tick();
            let _ = answer.send(out);
        });
        let mut seen = self.beat.value();
        let mut since = Instant::now();
        loop {
            match result.recv_timeout(POLL.min(idle)) {
                Ok(out) => return out,
                // The thread is gone (it panicked).
                Err(RecvTimeoutError::Disconnected) => {
                    self.dead.store(true, Ordering::SeqCst);
                    return Err(PortError::Other("The device thread stopped".to_string()));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if cancel.is_cancelled() {
                return Err(PortError::Cancelled);
            }
            let now = self.beat.value();
            if now != seen {
                seen = now;
                since = Instant::now();
            } else if since.elapsed() >= idle {
                self.dead.store(true, Ordering::SeqCst);
                return Err(PortError::Timeout);
            }
        }
    }
}
