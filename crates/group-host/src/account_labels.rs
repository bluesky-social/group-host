//! An account's labels where what it writes is read. The group labels an
//! account in its members space, which only members read; but an app
//! reading another space sees only that space's labels, as the spaces
//! convention has it, so it could not hide what the account wrote there.
//!
//! So the host keeps a copy of each such label of atproto's own values
//! (`!hide`, `!warn`, …) as the group, under the same key, in each other
//! space of the group the account is a writer in: written, changed and
//! deleted with it, and copied when the account first writes in a space.
//! Copies are the host's, not a moderator's act, so the queue has none of
//! them. A `!takedown` is not copied: it takes the account out of the
//! space's writers instead (`takedown.rs`), which no app needs a label to
//! follow, and while it does, the account has no copies there. A label of
//! the group's own values stays in the members space, where the labeler
//! defining it is; one the group writes in another space itself is never
//! touched.

use crate::Host;
use crate::group::members_space;
use crate::rbac::LABEL;
use crate::repo::Write;
use crate::takedown::TAKEDOWN;
use anyhow::Result;
use atproto::syntax;
use serde_json::Value;

/// Whether the group's `label` in its members space is copied where its
/// account writes: one of atproto's own values but a takedown, on an
/// account.
fn copied(label: &Value) -> bool {
    let account = label["uri"].as_str().is_some_and(syntax::is_did);
    let own = |v: &str| v.starts_with('!') && v != TAKEDOWN;
    account && label["val"].as_str().is_some_and(own)
}

impl Host {
    /// Brings the copies of `group`'s labels in its members space keyed
    /// `keys`, as they are now, up to date in each of its other spaces.
    pub(crate) async fn copy_account_labels(&self, group: &str, keys: &[&str]) -> Result<()> {
        for space in self.store.spaces_of(group)? {
            self.copy_labels_into(group, &space, keys).await?;
        }
        Ok(())
    }

    /// Makes the copies in `group`'s `space` of its labels on `repo` what
    /// they are to be, as it joins that space's writers, or is held out of
    /// them or let back in.
    pub(crate) async fn copy_labels_of(&self, group: &str, space: &str, repo: &str) -> Result<()> {
        let labels = self.group_records(group, &members_space(group), LABEL)?;
        let theirs = labels.iter().filter(|(_, label)| label["uri"] == repo);
        let keys: Vec<&str> = theirs.map(|(key, _)| key.as_str()).collect();
        self.copy_labels_into(group, space, &keys).await
    }

    /// Makes `group`'s labels in `space`, other than its members space,
    /// keyed `keys` what they are in the members space: copied where their
    /// account writes in `space`, not held out of its writers, and gone
    /// otherwise.
    async fn copy_labels_into(&self, group: &str, space: &str, keys: &[&str]) -> Result<()> {
        let members = members_space(group);
        if space == members {
            return Ok(());
        }
        let mut writes = Vec::new();
        for key in keys {
            let label = self.group_record(group, &members, LABEL, key)?;
            let label = label.filter(copied);
            let account = label.as_ref().and_then(|l| l["uri"].as_str());
            let writes_here = match account {
                Some(did) => self.store.standing(space, did)? == Some(false),
                None => false,
            };
            let wanted = label.filter(|_| writes_here);
            let copy = self.group_record(group, space, LABEL, key)?;
            let (collection, rkey) = (LABEL.to_string(), key.to_string());
            writes.push(match (wanted, copy) {
                (Some(value), None) => Write::Create {
                    collection,
                    rkey,
                    value,
                },
                (Some(value), Some(copy)) if value != copy => Write::Update {
                    collection,
                    rkey,
                    value,
                },
                (None, Some(_)) => Write::Delete { collection, rkey },
                _ => continue,
            });
        }
        if !writes.is_empty() {
            let made = self.space_write(group, space, &writes);
            made.await?;
        }
        Ok(())
    }
}
