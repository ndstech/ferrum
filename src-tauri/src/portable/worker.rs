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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How often a waiting caller looks at its cancel token.
const POLL: Duration = Duration::from_millis(50);
/// Silence allowed for work nobody waits for (releasing a stream).
const POSTED_IDLE: Duration = Duration::from_secs(30);

type Run<S> = Box<dyn FnOnce(&mut S, &Beat) + Send>;

struct Job<S> {
    idle: Duration,
    run: Run<S>,
}

#[derive(Default)]
struct Status {
    /// The job on the thread now: (last sign of progress, its idle limit, silence allowed now).
    running: Option<(Instant, Duration, Duration)>,
    dead: bool,
    ended: bool,
}

/// Progress signal of the running job.
#[derive(Clone, Default)]
pub struct Beat(Arc<Mutex<Status>>);

impl Beat {
    fn lock(&self) -> MutexGuard<'_, Status> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn tick(&self) {
        if let Some((last, idle, allowed)) = &mut self.lock().running {
            (*last, *allowed) = (Instant::now(), *idle);
        }
    }

    /// The next step may be silent for `longer` (the first page of a large folder).
    pub fn allow(&self, longer: Duration) {
        if let Some((last, idle, allowed)) = &mut self.lock().running {
            (*last, *allowed) = (Instant::now(), longer.max(*idle));
        }
    }
}

/// Counts the thread out of the abandoned ones when it ends, however it ends.
struct Ended {
    beat: Beat,
    abandoned: Arc<AtomicUsize>,
}

impl Drop for Ended {
    fn drop(&mut self) {
        let mut status = self.beat.lock();
        status.ended = true;
        status.running = None;
        if status.dead {
            self.abandoned.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

pub struct Worker<S> {
    jobs: Sender<Job<S>>,
    beat: Beat,
    abandoned: Arc<AtomicUsize>,
}

impl<S: 'static> Worker<S> {
    /// `init` runs on the new thread and builds the state there. `abandoned` counts the threads
    /// that were given up and have not ended yet.
    pub fn spawn(
        name: &str,
        abandoned: Arc<AtomicUsize>,
        init: impl FnOnce() -> S + Send + 'static,
    ) -> Result<Self, PortError> {
        let (jobs, inbox): (Sender<Job<S>>, Receiver<Job<S>>) = channel();
        let beat = Beat::default();
        let (theirs, count) = (beat.clone(), abandoned.clone());
        std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let _ended = Ended {
                    beat: theirs.clone(),
                    abandoned: count,
                };
                let mut state = init();
                for job in inbox {
                    theirs.lock().running = Some((Instant::now(), job.idle, job.idle));
                    (job.run)(&mut state, &theirs);
                    theirs.lock().running = None;
                }
            })
            .map_err(|e| PortError::Other(format!("Could not start the device thread: {e}")))?;
        Ok(Self {
            jobs,
            beat,
            abandoned,
        })
    }

    pub fn is_dead(&self) -> bool {
        let status = self.beat.lock();
        status.dead || status.ended
    }

    /// Give up on the thread (it is stuck, or it stopped).
    fn give_up(&self) {
        let mut status = self.beat.lock();
        if !status.dead && !status.ended {
            status.dead = true;
            self.abandoned.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// The running job has been silent longer than it may.
    fn stuck(&self) -> bool {
        matches!(self.beat.lock().running, Some((last, _, allowed)) if last.elapsed() >= allowed)
    }

    /// Fire and forget (releasing a stream). Never blocks.
    pub fn post(&self, job: impl FnOnce(&mut S) + Send + 'static) {
        let _ = self.jobs.send(Job {
            idle: POSTED_IDLE,
            run: Box::new(move |state, _| job(state)),
        });
    }

    /// Run `job` on the worker thread and wait for its answer. The idle clock runs only while a
    /// job is on the thread, so waiting behind a healthy long job never counts.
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
        let queued_cancel = cancel.clone();
        let _ = self.jobs.send(Job {
            idle,
            run: Box::new(move |state, beat| {
                // Cancelled or given up while waiting in the queue: do not start at all.
                let out = if queued_cancel.is_cancelled() {
                    Err(PortError::Cancelled)
                } else if beat.lock().dead {
                    Err(PortError::Timeout)
                } else {
                    job(state, beat)
                };
                beat.lock().running = None;
                let _ = answer.send(out);
            }),
        });
        loop {
            match result.recv_timeout(POLL.min(idle)) {
                Ok(out) => return out,
                // The thread is gone (it panicked).
                Err(RecvTimeoutError::Disconnected) => {
                    self.give_up();
                    return Err(PortError::Other("The device thread stopped".to_string()));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if cancel.is_cancelled() {
                return Err(PortError::Cancelled);
            }
            if self.stuck() {
                self.give_up();
                return Err(PortError::Timeout);
            }
        }
    }
}
