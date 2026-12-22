//! Takedowns: a `!takedown` label the group writes takes what it labels
//! out of the group's spaces as the host serves them, from its index
//! (`listSpaceRecords`) and the files there (`getSpaceBlob`), as the
//! spaces convention has a space's authority take content down.
//!
//! A takedown of a record, written in the space the record is in, takes
//! that record out (only the version it names, if it names one) and the
//! files it holds. A takedown of an account takes out all the account
//! wrote in the space it is written in; written in the members space,
//! where an account's labels go, in every space of the group. Deleting
//! the label, or its lapsing (`exp`), puts it all back. Only the group's
//! own labels count: one anyone else writes takes nothing down. What is
//! taken down stays in its writer's repo; the host only stops serving it,
//! but to a moderator reviewing it (`mod.querySubjectHistory`,
//! `getModSubjectBlob`) whom the space lets read it, as it was.
//!
//! An app reads a space from its writers' own servers, not from this
//! index, and can't read the members space unless it is let in. So an
//! account taken down is held out of the writer set too, as a space's
//! syncers see it (`listWriters`, `notifySpaceUpdate`): a repo out of the
//! set is no part of the space, to any app, whatever it makes of labels.
//! The host goes on keeping its writes and indexing them, for moderators,
//! so that all of it is back once the takedown is lifted. The members
//! space is left as it is: who reads it reads the label there, and a
//! member's confirmation says they are one. So is the group's own repo,
//! which holds the labels.

use crate::Host;
use crate::authority::{Access, repo_removed, repo_write};
use crate::group::members_space;
use crate::group_invites::millis_of;
use crate::index_api::SYNC_AT_MOST;
use crate::moderation::space_of;
use crate::rbac::LABEL;
use crate::store::Indexed;
use crate::time::now_millis;
use anyhow::Result;
use atproto::blob;
use atproto::{Cid, drisl, syntax};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

/// A record subject as a moderator reviews it: the space it is in, the
/// version the index holds, and whether the group took that down.
pub struct Reviewed {
    pub space: String,
    pub record: Indexed,
    pub taken_down: bool,
}

impl Host {
    /// The record `subject` names in one of `group`'s spaces, as the index
    /// holds it, for `me`, a moderator whom the space's policy lets read
    /// it: taken down or not. None for an account or a public record, nor
    /// for one `me` may not read or the index does not hold.
    pub async fn reviewed(&self, group: &str, subject: &str, me: &str) -> Result<Option<Reviewed>> {
        let Some((space, _)) = space_of(subject) else {
            return Ok(None);
        };
        let Some(hosted) = self.store.space(&space)? else {
            return Ok(None);
        };
        if !self.may(&space, &hosted, Some(me), Access::Read)? {
            return Ok(None);
        }
        // Read as a list of the space is: what the index has not read yet
        // first, for a few seconds at most.
        let synced = tokio::time::timeout(SYNC_AT_MOST, self.sync_space(&space)).await;
        tracing::debug!(space, ?synced, "read before reviewing");
        let rest = &subject[space.len() + 1..];
        let (repo, path) = rest.split_once('/').expect("a repo, then a path");
        let Some(record) = self.store.indexed_one(&space, repo, path)? else {
            return Ok(None);
        };
        let down = self.taken_down(group, &space)?;
        let taken_down = down.hides(subject, repo, &record.cid.to_string());
        Ok(Some(Reviewed {
            space,
            record,
            taken_down,
        }))
    }
}

/// The label that takes content down.
pub const TAKEDOWN: &str = "!takedown";

/// What the group's takedowns take out of one of its spaces.
#[derive(Debug, Default)]
pub struct TakenDown {
    /// Records, by URI, each with the version taken down if only one is.
    records: Vec<(String, Option<String>)>,
    /// Accounts everything of whose is.
    accounts: HashSet<String>,
}

impl TakenDown {
    /// Whether the record at `uri`, `repo`'s, as it is at `cid`, is taken
    /// down.
    pub fn hides(&self, uri: &str, repo: &str, cid: &str) -> bool {
        let named = |(at, version): &(String, Option<String>)| {
            at == uri && version.as_deref().is_none_or(|v| v == cid)
        };
        self.accounts.contains(repo) || self.records.iter().any(named)
    }
}

/// How often the writers held out are brought to the labels in force: a
/// takedown that lapses, or one from before the host held any out or that
/// came with a group moved here, is followed within it.
pub const HOLD_EVERY: Duration = Duration::from_secs(60);

/// Holds out the writers taken down in every space here, now and `every`
/// so often.
pub async fn holding(host: Arc<Host>, every: Duration) {
    loop {
        let held = host.hold_every_space();
        tracing::debug!(?held, "held out the writers taken down");
        tokio::time::sleep(every).await;
    }
}

impl Host {
    /// The accounts whose repos are held out of the writers of `space`,
    /// one of `group`'s: those it has taken down there but itself, and
    /// none in its members space.
    pub(crate) fn kept_out(&self, group: &str, space: &str) -> Result<HashSet<String>> {
        if space == members_space(group) {
            return Ok(HashSet::new());
        }
        let mut accounts = self.taken_down(group, space)?.accounts;
        accounts.remove(group);
        Ok(accounts)
    }

    /// Holds out of the writers of `space`, one of `group`'s, each it has
    /// taken down there, and lets back in each it no longer has, telling
    /// the space's syncers.
    fn hold_writers(&self, group: &str, space: &str) -> Result<()> {
        let _one_at_a_time = self.changing_writers();
        let out = self.kept_out(group, space)?;
        for writer in self.store.writers(space, None, u32::MAX)? {
            let (did, held) = (&writer.did, out.contains(&writer.did));
            if held == writer.held {
                continue;
            }
            let space_rev = self.clock.next();
            let prev = self.store.hold_writer(space, did, held, &space_rev)?;
            let (rev, data, prev) = (&writer.repo_rev, &writer.data, prev.as_deref());
            let update = match held {
                true => repo_removed(did, &space_rev, prev),
                false => repo_write(did, rev, data, &space_rev, prev),
            };
            self.forward(space, update, space_rev);
        }
        Ok(())
    }

    /// Brings the writers held out to `group`'s labels, as one was written
    /// or deleted in its space `labelled`: there, or in every space of the
    /// group for one in its members space.
    pub(crate) fn hold_labelled(&self, group: &str, labelled: &str) -> Result<()> {
        let spaces = match labelled == members_space(group) {
            true => self.store.spaces_of(group)?,
            false => vec![labelled.to_string()],
        };
        for space in &spaces {
            self.hold_writers(group, space)?;
        }
        Ok(())
    }

    /// Brings the writers held out of every space here to its group's
    /// labels, but a group's switched off, whose wait until it is on. One
    /// space failing leaves the rest no worse: it is tried again at the
    /// next round.
    pub fn hold_every_space(&self) -> Result<()> {
        for (space, group) in self.store.every_space()? {
            if self.active(&group).is_err() {
                continue;
            }
            if let Err(e) = self.hold_writers(&group, &space) {
                tracing::warn!(space, error = %format!("{e:#}"), "holding out the writers taken down failed");
            }
        }
        Ok(())
    }
}

impl Host {
    /// What the group's takedowns take out of `space`, one of `group`'s:
    /// its `!takedown` labels there, and those on accounts in the members
    /// space, each still in force.
    pub fn taken_down(&self, group: &str, space: &str) -> Result<TakenDown> {
        let here = self.group_records(group, space, LABEL)?;
        let members = members_space(group);
        let everywhere = match space == members {
            true => Vec::new(),
            false => self.group_records(group, &members, LABEL)?,
        };
        let now = now_millis();
        let lapsed = |exp: Option<&str>| exp.and_then(millis_of).is_some_and(|at| at <= now);
        let labels = here.iter().chain(&everywhere).map(|(_, label)| label);
        let mut down = TakenDown::default();
        for label in labels.filter(|l| l["val"] == TAKEDOWN && !lapsed(l["exp"].as_str())) {
            let uri = label["uri"].as_str().unwrap_or_default().to_string();
            // An account's label in the members space covers every space;
            // a record's covers only records in its own.
            if syntax::is_did(&uri) {
                down.accounts.insert(uri);
            } else {
                down.records
                    .push((uri, label["cid"].as_str().map(String::from)));
            }
        }
        Ok(down)
    }

    /// Whether `down` takes `repo`'s file `cid` out of `space`: everything
    /// of theirs is taken down there, or a record of theirs taken down, as
    /// the index holds it, holds the file.
    pub fn file_taken_down(
        &self,
        down: &TakenDown,
        space: &str,
        repo: &str,
        cid: &Cid,
    ) -> Result<bool> {
        if down.accounts.contains(repo) {
            return Ok(true);
        }
        let theirs = format!("{space}/{repo}/");
        let paths = down
            .records
            .iter()
            .filter_map(|(uri, _)| Some((uri, uri.strip_prefix(&theirs)?)));
        for (uri, path) in paths {
            let found = self.store.indexed_one(space, repo, path)?;
            let holds = found.is_some_and(|r| {
                let value = drisl::decode(&r.value).expect("a record the host indexed");
                down.hides(uri, repo, &r.cid.to_string())
                    && blob::refs(&value.to_json()).iter().any(|b| b.cid == *cid)
            });
            if holds {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
