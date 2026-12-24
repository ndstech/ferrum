//! FER-609: which file jobs run right now, so that installing an update never kills one.
//!
//! Every engine that changes files holds a [`Guard`] while it works. Installing takes a
//! [`Freeze`]: it is only granted when no guard is held, and while it lives a new job waits in
//! [`Registry::enter`]. When the installer starts, the process exits and the waiting job never
//! begins; when the installer does not start, the freeze is dropped and the job goes on.

use std::sync::{Condvar, Mutex, MutexGuard};

/// Kind of work that must not be interrupted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    /// A job of the operation queue (copy, move, create); the queue itself names the kind.
    Queue,
    Delete,
    Archive,
    Sync,
    RecycleBin,
}

const KINDS: [Job; 5] = [
    Job::Queue,
    Job::Delete,
    Job::Archive,
    Job::Sync,
    Job::RecycleBin,
];

struct State {
    running: [usize; KINDS.len()],
    frozen: bool,
}

pub struct Registry {
    state: Mutex<State>,
    thawed: Condvar,
}

static GLOBAL: Registry = Registry::new();

/// The registry of this process.
pub fn global() -> &'static Registry {
    &GLOBAL
}

/// Marks a job of this process as running until the guard is dropped.
pub fn enter(job: Job) -> Guard<'static> {
    GLOBAL.enter(job)
}

impl Registry {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                running: [0; KINDS.len()],
                frozen: false,
            }),
            thawed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Waits while an installer is being started. A freeze is only granted when nothing runs, so
    /// a job nested inside another one (a sync that recycles a file) can never wait here.
    pub fn enter(&self, job: Job) -> Guard<'_> {
        let mut state = self.lock();
        while state.frozen {
            state = self.thawed.wait(state).unwrap_or_else(|p| p.into_inner());
        }
        state.running[job as usize] += 1;
        Guard {
            registry: self,
            job,
        }
    }

    /// Holds back new jobs. `Err` lists what runs now (empty when another freeze is held).
    pub fn freeze(&self) -> Result<Freeze<'_>, Vec<Job>> {
        let mut state = self.lock();
        let running: Vec<Job> = KINDS
            .into_iter()
            .filter(|job| state.running[*job as usize] > 0)
            .collect();
        if state.frozen || !running.is_empty() {
            return Err(running);
        }
        state.frozen = true;
        Ok(Freeze { registry: self })
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

#[must_use]
pub struct Guard<'a> {
    registry: &'a Registry,
    job: Job,
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.registry.lock().running[self.job as usize] -= 1;
    }
}

#[must_use]
pub struct Freeze<'a> {
    registry: &'a Registry,
}

impl Drop for Freeze<'_> {
    fn drop(&mut self) {
        self.registry.lock().frozen = false;
        self.registry.thawed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_running_job_refuses_the_freeze_until_it_ends() {
        let registry = Registry::new();
        let delete = registry.enter(Job::Delete);
        let sync = registry.enter(Job::Sync);
        let nested = registry.enter(Job::Delete);
        assert_eq!(registry.freeze().err(), Some(vec![Job::Delete, Job::Sync]));
        drop(delete);
        drop(sync);
        assert_eq!(registry.freeze().err(), Some(vec![Job::Delete]));
        drop(nested);
        assert!(registry.freeze().is_ok());
    }

    #[test]
    fn a_new_job_waits_while_the_installer_starts() {
        let registry = Arc::new(Registry::new());
        let freeze = registry.freeze().expect("idle");
        assert!(registry.freeze().is_err(), "only one freeze at a time");
        let (sent, started) = mpsc::channel();
        let other = Arc::clone(&registry);
        let worker = std::thread::spawn(move || {
            let _guard = other.enter(Job::Archive);
            sent.send(()).unwrap();
        });
        assert!(started.recv_timeout(Duration::from_millis(150)).is_err());
        drop(freeze);
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.join().unwrap();
    }
}
