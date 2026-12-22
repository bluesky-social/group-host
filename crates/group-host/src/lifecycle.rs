//! An account switched off, back on, taken down, and deleted, as a PDS
//! does to an account, and the relays told of each.
//!
//! While it is off, nothing reads its repos or its spaces and nothing
//! writes as it; who may switch it back on is kept with it, as nothing
//! can read its memberships to say. Taken down by the host's operators it
//! is off the same way, but only they bring it back, and as it was: one
//! its stewards had switched off is still off. Deleted, it is gone from
//! the host, and its DID ended in the directory.

use crate::Host;
use crate::repo::{account_status, identity};
use crate::store::{Deactivation, Off};
use crate::time::now_millis;
use crate::xrpc::internal;
use anyhow::{Context, Result};
use atproto_server::Error;
use axum::http::StatusCode;

/// The refusal of a repo whose account is off, by why.
fn refusal(did: &str, off: Off) -> Error {
    let (name, why) = match off {
        Off::TakenDown => ("RepoTakendown", "has been taken down"),
        Off::Deactivated => ("RepoDeactivated", "is deactivated"),
    };
    Error::new(StatusCode::BAD_REQUEST, name, format!("{did} {why}"))
}

impl Host {
    /// How `did`'s stewards switched it off, if they did.
    pub fn deactivation(&self, did: &str) -> Result<Option<Deactivation>, Error> {
        self.store.deactivation(did).map_err(internal)
    }

    /// Whether `did` is off, and why.
    pub fn off(&self, did: &str) -> Result<Option<Off>, Error> {
        self.store.off(did).map_err(internal)
    }

    /// Refuses `did` if it is off.
    pub fn active(&self, did: &str) -> Result<(), Error> {
        match self.off(did)? {
            Some(off) => Err(refusal(did, off)),
            None => Ok(()),
        }
    }

    /// Refuses `did` if the host's operators took it down, which its
    /// stewards can't change.
    pub fn not_taken_down(&self, did: &str) -> Result<(), Error> {
        match self.off(did)? {
            Some(Off::TakenDown) => Err(refusal(did, Off::TakenDown)),
            _ => Ok(()),
        }
    }

    /// Takes `did` down, by the operator `by`: `false` if it was down.
    pub fn take_down(&self, did: &str, by: &str) -> Result<bool> {
        let events = [account_status(did, Some(Off::TakenDown.status()))];
        let done = self.store.take_down(did, now_millis(), by, &events)?;
        self.announce();
        Ok(done)
    }

    /// Brings `did` back from being taken down, still off if its stewards
    /// had switched it off: `false` if it was not down.
    pub fn restore(&self, did: &str) -> Result<bool> {
        let off = self.store.deactivation(did)?;
        let status = off.map(|_| Off::Deactivated.status());
        let done = self.store.restore(did, &[account_status(did, status)])?;
        self.announce();
        Ok(done)
    }

    /// Switches `did` off, by `by`, for `stewards` to switch back on:
    /// `false` if it was off.
    pub fn deactivate_account(&self, did: &str, by: &str, stewards: &[String]) -> Result<bool> {
        let events = [account_status(did, Some("deactivated"))];
        let done = self
            .store
            .deactivate(did, now_millis(), by, stewards, &events)?;
        self.announce();
        Ok(done)
    }

    /// Switches `did` back on: `false` if it was on.
    pub fn activate_account(&self, did: &str) -> Result<bool> {
        let done = self.store.activate(did, &[account_status(did, None)])?;
        self.announce();
        Ok(done)
    }

    /// Switches on `did`, arrived from another server as `handle`: the
    /// relays told who it is now, and that it is on.
    pub fn activate_arrived(&self, did: &str, handle: &str) -> Result<bool> {
        let told = [identity(did, handle), account_status(did, None)];
        let done = self.store.activate(did, &told)?;
        self.announce();
        Ok(done)
    }

    /// Ends `did` in the directory, as only this host holds a key to it,
    /// then deletes it from the host whole. Whether its DID was ended.
    ///
    /// The DID goes first: once the account is gone, nobody could ask
    /// again, and a DID nobody else can end would stay live with nothing
    /// behind it. The directory unreachable or refusing, the account stays
    /// as it was, to be deleted again.
    pub async fn delete_account(&self, did: &str) -> Result<bool> {
        let ended = self.tombstone(did).await?;
        let blobs = self
            .store
            .delete_account(did, &[account_status(did, Some("deleted"))])?;
        self.remove_blobs(blobs.iter().map(|cid| (did, cid)));
        self.announce();
        Ok(ended)
    }

    /// Ends `did` in the directory, if nobody but this host could ever use
    /// it again: with a steward's recovery key on it, it is theirs to keep,
    /// to bring the group back elsewhere, and is left alone. Whether it is
    /// ended, as it is already when asked again.
    async fn tombstone(&self, did: &str) -> Result<bool> {
        let last = self.plc.last_op(did).await?;
        let ours = self.secrets.rotation.public().did_key();
        let op = match &last {
            atproto::plc::Signed::Tombstone { .. } => return Ok(true),
            atproto::plc::Signed::Update { op, .. } => op,
        };
        if op.rotation_keys.iter().any(|k| *k != ours) {
            return Ok(false);
        }
        let end = atproto::plc::tombstone(last.cid(), &self.secrets.rotation);
        self.plc.publish(did, &end).await.context("tombstoning")?;
        Ok(true)
    }
}
