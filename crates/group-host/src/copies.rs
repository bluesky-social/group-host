//! The accounts being copied here now (`import.rs`): how far each copy is,
//! the task making it, where it goes on by itself, and why the last one of
//! an account that failed did.
//!
//! One copy of an account runs at a time, held by its [`Copying`]. All of
//! it is in memory: a host stopped partway makes no copy, and what it had
//! copied is a move started and never whole (`import::Pending`).

use atproto_server::Error;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::task::JoinHandle;

/// How far a copy is: what it is copying, how many it has, and of how
/// many, none until it knows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SoFar {
    pub(crate) step: &'static str,
    pub(crate) done: usize,
    pub(crate) of: usize,
}

struct Now {
    so_far: SoFar,
    task: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Held {
    now: BTreeMap<String, Now>,
    failed: BTreeMap<String, Error>,
}

/// Every copy under way, by the account's DID.
#[derive(Default)]
pub(crate) struct Copies(Mutex<Held>);

impl Copies {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap()
    }

    /// Holds `did` as being copied, until what this answers is dropped,
    /// however its copy ends: none while another copy of it is held.
    pub(crate) fn hold(self: &Arc<Self>, did: &str) -> Option<Copying> {
        let mut held = self.held();
        if held.now.contains_key(did) {
            return None;
        }
        held.failed.remove(did);
        let so_far = SoFar {
            step: "files",
            done: 0,
            of: 0,
        };
        let now = Now { so_far, task: None };
        held.now.insert(did.to_string(), now);
        Some(Copying {
            all: self.clone(),
            did: did.to_string(),
        })
    }

    /// Runs `work`, which holds `did` as being copied, on its own, whoever
    /// asked for it gone, until it ends or is stopped ([`Copies::stop`]).
    pub(crate) fn run(&self, did: &str, work: impl Future<Output = ()> + Send + 'static) {
        // Locked until the task is kept, so it can't let go of `did` first.
        let mut held = self.held();
        let task = tokio::spawn(work);
        let now = held.now.get_mut(did).expect("held as being copied");
        now.task = Some(task);
    }

    /// Stops the task copying `did`, if one is, and waits for it to let go.
    /// A copy its caller waits on goes on.
    pub(crate) async fn stop(&self, did: &str) {
        let task = self.held().now.get_mut(did).and_then(|n| n.task.take());
        if let Some(task) = task {
            task.abort();
            let ended = task.await;
            tracing::info!(did, ?ended, "stopped copying an account here");
        }
    }

    /// How far the copy of `did` is, while one is under way.
    pub(crate) fn so_far(&self, did: &str) -> Option<SoFar> {
        self.held().now.get(did).map(|now| now.so_far)
    }

    /// Why the last copy of `did` failed, if it did and none started since.
    pub(crate) fn why_failed(&self, did: &str) -> Option<Error> {
        self.held().failed.get(did).cloned()
    }
}

/// An account being copied here, for as long as this is held: no other
/// copy of it starts, and this one is not discarded.
pub(crate) struct Copying {
    all: Arc<Copies>,
    pub(crate) did: String,
}

impl Copying {
    /// The copy is at `step` now, of `of` things, none of them done.
    pub(crate) fn step(&self, step: &'static str, of: usize) {
        let mut held = self.all.held();
        let now = held.now.get_mut(&self.did).expect("held");
        now.so_far = SoFar { step, done: 0, of };
    }

    /// One more of the step's things is done.
    pub(crate) fn one_done(&self) {
        let mut held = self.all.held();
        let now = held.now.get_mut(&self.did).expect("held");
        now.so_far.done += 1;
    }

    /// The copy failed, and why.
    pub(crate) fn failed(&self, why: Error) {
        let mut held = self.all.held();
        held.failed.insert(self.did.clone(), why);
    }
}

impl Drop for Copying {
    fn drop(&mut self) {
        self.all.held().now.remove(&self.did);
    }
}
