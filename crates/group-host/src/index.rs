//! The host's index of its groups' spaces: what each writer has written
//! in each, read from wherever their repo is, so the host can answer for
//! the space (`listSpaceRecords`) to whoever its policy lets read.
//!
//! The host is each space's authority, so it knows its writer set: each
//! writer's revision and digest as their host last said. When a writer's
//! digest is not the one the index came to, the index reads their repo:
//! from the store, for a writer here; otherwise from their PDS, as any
//! syncer reads a space (`atproto_client::space`), with a credential the
//! group issues itself and a secret agreed against the writer's
//! `#atproto_kem` key for each request. It reads on from its oplog when it
//! has read the repo before, moving the set hash by each write, and checks
//! it against the commit their host vouches for; or reads it whole, as a
//! STAR archive, and checks it the same way. A record that is not a DRISL
//! map is left out.

use crate::Host;
use crate::authority::Access;
use crate::store::SpaceHead;
use crate::time::now_millis;
use anyhow::{Context, Result, ensure};
use atproto::space::LtHash;
use atproto::space_auth::{self, Kind, Make};
use atproto::{Cid, Curve, Keypair, PublicKey, Value, did, drisl};
use atproto_client::identity;
use atproto_client::space::{self, Credential, OplogFrom};
use atproto_client::xrpc::Xrpc;
use serde_json::Value as Json;
use std::collections::BTreeMap;

/// The most bytes a repo, or a page of its oplog, is read for.
pub const REPO_AT_MOST: usize = 64 * 1024 * 1024;

/// What the index learned of a repo: by path, each record's CID and
/// DRISL, or none for one taken out.
type Changes = BTreeMap<String, Option<(Cid, Vec<u8>)>>;

/// A writer's repo in a space, at their PDS, and what lets the index read
/// it.
struct Remote {
    space: String,
    did: String,
    /// Their PDS, a host others' data names, read up to [`REPO_AT_MOST`].
    at: Xrpc,
    kem: PublicKey,
    /// The group's to its own space.
    credential: Credential,
}

/// A record's DRISL, if it is a map.
fn record_bytes(value: &Json) -> Option<Vec<u8>> {
    let record = Value::from_json(value).ok();
    let record = record.filter(|v| matches!(v, Value::Map(_)))?;
    Some(drisl::encode(&record))
}

impl Host {
    /// Marks `space` for the index to read, and wakes it.
    pub(crate) fn reindex(&self, space: &str) {
        self.indexing
            .lock()
            .expect("not poisoned")
            .insert(space.to_string());
        self.index_wake.notify_one();
    }

    /// Reads each space marked since the last time.
    pub async fn index_pending(&self) {
        let pending = std::mem::take(&mut *self.indexing.lock().expect("not poisoned"));
        for space in pending {
            let synced = self.sync_space(&space).await;
            tracing::info!(space, ?synced, "indexed");
        }
    }

    /// Brings the index of `space`, a group's here, to its writer set.
    pub async fn sync_space(&self, space: &str) -> Result<()> {
        let Some(hosted) = self.store.space(space)? else {
            return Ok(());
        };
        for writer in self.store.writers(space, None, u32::MAX)? {
            // One the space no longer lets write is no longer kept.
            if !self.may(space, &hosted, Some(&writer.did), Access::Write)? {
                self.store.unindex(space, &writer.did)?;
                continue;
            }
            let indexed = self.store.index_state(space, &writer.did)?;
            let at = indexed
                .as_ref()
                .map(|h| LtHash::from_state(&h.state).map(|s| s.digest()));
            if let Some(Ok(digest)) = at
                && digest.as_slice() == writer.data.as_slice()
            {
                continue;
            }
            let synced = self
                .sync_writer(space, &hosted.authority, &writer.did, indexed)
                .await;
            if let Err(e) = synced {
                tracing::warn!(space, repo = writer.did, error = %format!("{e:#}"), "a writer not indexed");
            }
        }
        Ok(())
    }

    async fn sync_writer(
        &self,
        space: &str,
        authority: &str,
        did: &str,
        indexed: Option<SpaceHead>,
    ) -> Result<()> {
        // A writer here: their repo is in the store.
        if self.store.account(did)?.is_some_and(|a| a.did == did) {
            let head = self
                .store
                .space_head(did, space)?
                .context("a writer with no repo")?;
            let records = self.store.space_records(did, space)?;
            let changes = records
                .into_iter()
                .map(|(path, bytes)| (path, Some((Cid::of_cbor(&bytes), bytes))))
                .collect();
            return self
                .store
                .index(space, did, &head, true, &changes, now_millis());
        }
        let remote = self.remote(space, authority, did).await?;
        if let Some(from) = indexed {
            match self.read_on(&remote, &from).await {
                Ok(()) => return Ok(()),
                Err(e) => {
                    tracing::info!(space, repo = did, error = %format!("{e:#}"), "reading the repo whole")
                }
            }
        }
        self.read_whole(&remote).await
    }

    /// A credential to `space` that the group `authority` issues itself,
    /// bound to a key made for it alone: what the host reads its groups'
    /// spaces at their writers' PDSes with, as any syncer would.
    pub(crate) fn own_credential(&self, authority: &str, space: &str) -> Result<Credential> {
        let key = Keypair::generate(Curve::P256);
        let signing = self
            .store
            .account(authority)?
            .context("the authority is here")?
            .signing;
        let kid = key.public().did_key();
        let make = Make {
            iss: authority,
            sub: space,
            key_id: Some(&kid),
            ..Make::default()
        };
        let now = now_millis() as u64 / 1000;
        let jwt = space_auth::create(Kind::Credential, &make, &signing, now)?;
        Ok(Credential::new(&jwt, key)?)
    }

    /// `did`'s repo in `space`, at their PDS, with a credential to it the
    /// group `authority` issues itself.
    async fn remote(&self, space: &str, authority: &str, did: &str) -> Result<Remote> {
        let doc = self.identity.document_now(did).await?;
        let pds = identity::pds(did, &doc, self.guarded.guard())?;
        let kem = did::kem_key(&doc).context("a writer with no #atproto_kem key")?;
        Ok(Remote {
            space: space.into(),
            did: did.into(),
            at: Xrpc::new(self.reading.clone(), &pds).at_most(REPO_AT_MOST),
            kem,
            credential: self.own_credential(authority, space)?,
        })
    }

    /// Reads on from `from`: each page of the writes since, the set hash
    /// moved by each, checked against the commit they come to.
    async fn read_on(&self, remote: &Remote, from: &SpaceHead) -> Result<()> {
        let hash = LtHash::from_state(&from.state)?;
        let writer = (remote.did.as_str(), &remote.kem);
        // Read to the head in one call: no page is left to read on.
        let start = OplogFrom {
            since: Some(from.rev.clone()),
            cursor: None,
            hash,
            pending: Vec::new(),
        };
        let read = space::list_repo_ops(&remote.at, &remote.credential, writer, start, usize::MAX);
        let oplog = read.await?;
        let (changed, unreadable) = oplog.changes(|_| true)?;
        // A record that is not what its write made was written again
        // since: the repo is read whole instead.
        ensure!(unreadable.is_empty(), "a record not of its CID");
        let mut changes = Changes::new();
        for change in changed {
            let put = match change.value {
                None => None,
                Some(value) => {
                    let bytes = record_bytes(&value).context("a write that is no record")?;
                    Some((Cid::of_cbor(&bytes), bytes))
                }
            };
            changes.insert(format!("{}/{}", change.collection, change.rkey), put);
        }
        let head = SpaceHead {
            rev: oplog.commit.rev,
            state: oplog.hash.state(),
        };
        self.store.index(
            &remote.space,
            &remote.did,
            &head,
            false,
            &changes,
            now_millis(),
        )
    }

    /// Reads the repo whole, from its STAR archive, checked against the
    /// commit it opens with.
    async fn read_whole(&self, remote: &Remote) -> Result<()> {
        let writer = (remote.did.as_str(), &remote.kem);
        let repo = space::get_repo(&remote.at, &remote.credential, writer).await?;
        // Hashed as it is, kept only if it is a record.
        for left in &repo.unreadable {
            tracing::warn!(
                space = remote.space,
                repo = remote.did,
                path = format!("{}/{}", left.collection, left.rkey),
                "a record that is not a DRISL map, left out"
            );
        }
        let changes = repo
            .records
            .iter()
            .map(|r| {
                let bytes = record_bytes(&r.value).expect("a record read whole is a map");
                (format!("{}/{}", r.collection, r.rkey), Some((r.cid, bytes)))
            })
            .collect();
        // The archive's records came to its commit as it was read.
        let head = SpaceHead {
            rev: repo.commit.rev,
            state: repo.hash.state(),
        };
        self.store.index(
            &remote.space,
            &remote.did,
            &head,
            true,
            &changes,
            now_millis(),
        )
    }
}
