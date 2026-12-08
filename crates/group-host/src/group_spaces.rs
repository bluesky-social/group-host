//! A group's spaces as their authority keeps them, made, changed, read
//! and ended through atproto's own methods (`com.atproto.space.
//! createSpace`, `updateSpace`, `getSpace`, `deleteSpace`), and listed
//! (`listSpaces`), by a session as the group: an app's, or a group token
//! from `getGroupAuth`. Such a session reads a space as any reader does,
//! with a credential, for which it asks a delegation token here
//! (`getDelegationToken`), as a PDS gives one to an app signed in as one
//! of its accounts.
//!
//! Each space is kept under a policy, `org.atgrp.policy`: for each
//! role, whether its holders read the space, whether they write in it in
//! their own name (and so are in its writer set), and the permissions
//! they hold there acting as the group; whether anyone may read it; and
//! whether it is left out of the group's index. The host keeps the
//! policy, publishes it in the space as the group's
//! `com.atproto.space.policy/self`, and keeps the index, the
//! `org.atgrp.space` entries in the members space, in step with it: both
//! are written by the host alone. The meta and members spaces are never
//! in the index, so `unlisted` means nothing in their policies. A space
//! under any other policy is refused (`UnsupportedPolicy`).
//!
//! Making a space takes `manage=create` in the session's scope and a role
//! granting `space.create`. Changing one takes `manage=update`, and a role
//! granting `space.configure` or a grant in the space's policy managing
//! updates; ending one, `manage=delete` likewise. A change grants no more
//! than its user holds: it changes only the grants of roles they may
//! assign, adds only permissions they hold, and grants reading or writing the
//! space (to a role, or reading to anyone) only to one who reads or
//! writes it. Who loses writing leaves the writer set. The meta and
//! members spaces come and go with the group, and `member`, which every
//! member holds, keeps reading and writing the members space, which
//! nobody else reads (`MembersSpaceFixed`).
//!
//! A space is read, and listed, by a session whose scope reads it, for a
//! member who reads it or may change it; and the inboxes the group keeps
//! invites in are listed for a member who may invite.

use crate::Host;
use crate::api::{Params, invalid, invalid_cursor, page, paged, param};
use crate::group::{did_rkey, members_space, meta_space};
use crate::group_invites::is_inbox;
use crate::lexicons::lexicons;
use crate::member_writes::{can_assign, held};
use crate::oauth_resource::{Acting, Refusal};
use crate::oauth_scope::SpaceScope;
use crate::rbac::{Grant, NS, POLICY, Policy, PolicyGrant, assigns};
use crate::repo::{Asked, Write};
use crate::scopes::covers;
use crate::space_api::now;
use crate::space_policy::{self, MEMBER_RECORD, publishes_members};
use crate::time::{iso, now_millis};
use crate::token_writes::{missing, text};
use crate::xrpc::internal;
use atproto::space::{LtHash, SpaceRef};
use atproto::space_auth::{self, Kind, Make, space_host_aud};
use atproto::syntax;
use atproto_server::Error;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

type Answer = Result<Json<Value>, Refusal>;

/// The record a space's policy is published as, in the group's repo there.
pub const PUBLISHED: &str = "com.atproto.space.policy";

fn refused(error: &'static str, message: impl Into<String>) -> Error {
    Error::new(StatusCode::BAD_REQUEST, error, message)
}

fn not_authorized(message: impl Into<String>) -> Error {
    Error::new(StatusCode::FORBIDDEN, "NotAuthorized", message)
}

fn not_found() -> Error {
    refused("SpaceNotFound", "the group has no such space")
}

/// The space `uri` names: or `InvalidRequest`.
pub(crate) fn space_ref(uri: &str) -> Result<SpaceRef, Error> {
    SpaceRef::parse(uri).map_err(|e| invalid(e.to_string()))
}

/// The space an archive names: or `InvalidSpaceUri`, as the reference PDS
/// refuses it, for one atproto's archive readers let through but that is
/// no space, such as one with a fragment.
pub(crate) fn archived_space(uri: &str) -> Result<SpaceRef, Error> {
    SpaceRef::parse(uri).map_err(|e| refused("InvalidSpaceUri", e.to_string()))
}

/// Refuses `space` unless `group` is its authority: another account's
/// space is `NotAuthorized`, as atproto's methods answer it, once the
/// session's scope reaches it.
pub(crate) fn governs(group: &str, space: &SpaceRef) -> Result<(), Error> {
    match space.authority == group {
        true => Ok(()),
        false => Err(refused(
            "NotAuthorized",
            "the group is not the space's authority",
        )),
    }
}

/// Refuses unless `acting`'s scope lets it `op` (`create`, `update`,
/// `delete`) `space` itself: `ScopeMissing`.
pub(crate) fn scoped_to_manage(acting: &Acting, space: &SpaceRef, op: &str) -> Result<(), Error> {
    match acting.permissions.manages(space, op) {
        true => Ok(()),
        false => Err(missing(format!("space:{}?manage={op}", space.kind))),
    }
}

/// Refuses unless `acting`'s scope lets it read the group's own repo in
/// `space`, or more: `ScopeMissing`.
pub(crate) fn scoped_to_read(acting: &Acting, space: &SpaceRef) -> Result<(), Error> {
    match acting.permissions.space(space, None, "read_self") {
        true => Ok(()),
        false => Err(missing(format!("space:{}?action=read_self", space.kind))),
    }
}

/// The index's collection.
fn index() -> String {
    format!("{NS}.space")
}

/// Whether `kind` is one of the two space types every group has.
fn reserved(kind: &str) -> bool {
    kind == format!("{NS}.meta") || kind == format!("{NS}.members")
}

/// Refuses `input` to `nsid` unless its lexicon describes it.
pub(crate) fn described(nsid: &str, input: &Value) -> Result<(), Error> {
    let checked = lexicons().validate_input(nsid, input);
    checked.map_err(|e| invalid(e.to_string()))
}

/// The policy `policy` asks for, as kept: one of atproto's, as
/// `space_policy` keeps it; or this host's own, as its lexicon describes
/// it, one grant a role, each of a role the group has, and each
/// permission a space scope.
fn checked_policy(host: &Host, group: &str, policy: &Value) -> Result<Value, Error> {
    if policy["$type"] != POLICY {
        return space_policy::normalized(policy);
    }
    let checked = lexicons().validate(POLICY, policy);
    checked.map_err(|e| invalid(e.to_string()))?;
    let roles = host.group_records(group, &members_space(group), &format!("{NS}.role"));
    let roles = roles.map_err(internal)?;
    let mut seen = BTreeSet::new();
    let grants = policy["grants"].as_array().into_iter().flatten();
    for grant in grants {
        let role = grant["role"].as_str().expect("its lexicon requires it");
        if !seen.insert(role) {
            return Err(invalid(format!("{role} has more than one grant")));
        }
        if !roles.iter().any(|(r, _)| r == role) {
            return Err(invalid(format!("the group has no role {role}")));
        }
        let permissions = grant["permissions"].as_array().into_iter().flatten();
        for scope in permissions.filter_map(Value::as_str) {
            if SpaceScope::parse(scope).is_none() {
                return Err(invalid(format!("{scope} is no space permission")));
            }
        }
    }
    Ok(policy.clone())
}

impl Host {
    /// Whether a holder of `roles` reads the space at `uri`, as its policy
    /// has it; none for a space not here.
    pub(crate) fn reads_space(&self, uri: &str, roles: &[String]) -> Result<bool, Error> {
        let policy = self.policy(uri).map_err(internal)?;
        Ok(policy.is_some_and(|p| p.can_read(roles)))
    }

    /// Lists the space at `uri` in `group`'s index, unless it is there.
    async fn index_space(&self, group: &str, uri: &str) -> Result<(), Error> {
        if self.entry_of(group, uri)?.is_some() {
            return Ok(());
        }
        let at = iso(now_millis());
        let entry = json!({"$type": index(), "space": uri, "createdAt": at});
        let listed = Write::Create {
            collection: index(),
            rkey: self.clock.next(),
            value: entry,
        };
        self.space_write(group, &members_space(group), &[listed])
            .await?;
        Ok(())
    }

    /// Takes the space at `uri` out of `group`'s index, if it is there.
    async fn unindex_space(&self, group: &str, uri: &str) -> Result<(), Error> {
        let Some(rkey) = self.entry_of(group, uri)? else {
            return Ok(());
        };
        let gone = Write::Delete {
            collection: index(),
            rkey,
        };
        self.space_write(group, &members_space(group), &[gone])
            .await?;
        Ok(())
    }

    /// The key of `uri`'s entry in `group`'s index, if it has one.
    fn entry_of(&self, group: &str, uri: &str) -> Result<Option<String>, Error> {
        let entries = self.group_records(group, &members_space(group), &index());
        let entries = entries.map_err(internal)?;
        Ok(entries
            .into_iter()
            .find(|(_, e)| e["space"] == uri)
            .map(|(rkey, _)| rkey))
    }

    /// Publishes `policy`, the policy of `group`'s space at `uri`, as the
    /// group's `com.atproto.space.policy/self` there, unless it is so
    /// already, or takes it back if the policy is not to be published; and
    /// lists the space in the group's index, or takes it out, as the policy
    /// says: but for the meta and members spaces, which are never listed,
    /// and those under atproto's policies, which are in no index.
    pub(crate) async fn publish_policy(
        &self,
        group: &str,
        uri: &str,
        policy: &Value,
    ) -> Result<(), Error> {
        self.publish(group, uri, policy, (Vec::new(), false)).await
    }

    /// Publishes `policy` as [`Host::publish_policy`] does, `beside` in
    /// the same commit; `again`, its record put even as it is, as a space
    /// set under a policy is published again wherever it says.
    async fn publish(
        &self,
        group: &str,
        uri: &str,
        policy: &Value,
        (beside, again): (Vec<Write>, bool),
    ) -> Result<(), Error> {
        let (collection, rkey) = (PUBLISHED.to_string(), "self".to_string());
        let record = match space_policy::publishes_policy(policy) {
            true => Write::Update {
                collection,
                rkey,
                value: json!({"$type": PUBLISHED, "policy": policy}),
            },
            false => Write::Delete { collection, rkey },
        };
        let writes: Vec<Write> = std::iter::once(record).chain(beside).collect();
        let puts = Asked {
            put: true,
            again,
            ..Asked::default()
        };
        self.space_write_asked(group, uri, &writes, &puts).await?;
        if uri == meta_space(group) || uri == members_space(group) {
            return Ok(());
        }
        match policy["unlisted"] == true || policy["$type"] != POLICY {
            true => self.unindex_space(group, uri).await,
            false => self.index_space(group, uri).await,
        }
    }

    /// Publishes each of `members` (DID, reading, writing) of `group`'s
    /// memberspace at `uri` as the group's `com.atproto.memberspace.member`
    /// there, each put again even as it is, or, `publish` false, takes
    /// back each published, as one commit; nothing to put or take back
    /// makes none.
    pub(crate) async fn publish_members(
        &self,
        group: &str,
        uri: &str,
        members: &[(String, bool, bool)],
        publish: bool,
    ) -> Result<(), Error> {
        let puts = Asked {
            put: true,
            again: true,
            ..Asked::default()
        };
        let writes = member_writes(members, publish);
        self.space_write_asked(group, uri, &writes, &puts).await?;
        Ok(())
    }

    /// Makes the space `body` asks for (`com.atproto.space.createSpace`)
    /// as `acting`, for a member whose roles may make spaces: kept under
    /// its policy, published, and listed unless unlisted. Its URI.
    pub(crate) async fn create_space_as(
        &self,
        acting: &Acting,
        body: &Value,
    ) -> Result<String, Error> {
        described("com.atproto.space.createSpace", body)?;
        let (group, member) = (&acting.grant.group, &acting.grant.member);
        self.active(group)?;
        let kind = body["spaceType"].as_str().expect("its lexicon requires it");
        let skey = match body["skey"].as_str() {
            Some(skey) => skey.to_string(),
            None => self.clock.next(),
        };
        if reserved(kind) {
            return Err(invalid("the meta and members spaces come with the group"));
        }
        let space = SpaceRef {
            authority: group.clone(),
            kind: kind.into(),
            skey: skey.clone(),
        };
        if !acting.permissions.manages(&space, "create") {
            return Err(missing(format!("space:{kind}?manage=create")));
        }
        if !self.may_do(group, member, "space.create")? {
            return Err(not_authorized("no role of yours may make spaces"));
        }
        let policy = checked_policy(self, group, &body["policy"])?;
        let uri = self.create_space(group, kind, &skey, &policy)?;
        // A space whose policy is not published could not be read for what
        // it is: it is made whole or not at all.
        if let Err(e) = self.publish_policy(group, &uri, &policy).await {
            self.end_space(group, &uri).map_err(internal)?;
            return Err(e);
        }
        let logged = self.record(
            group,
            member,
            Some(&acting.grant.client_id),
            &format!("created space {uri}"),
        );
        logged.map_err(internal)?;
        Ok(uri)
    }

    /// The space `uri` names, `group`'s, as kept: `InvalidRequest` for no
    /// space, `NotAuthorized` for another account's, and `SpaceNotFound`
    /// for one not kept.
    pub(crate) fn own(&self, group: &str, uri: &str) -> Result<(SpaceRef, Policy), Error> {
        let space = space_ref(uri)?;
        governs(group, &space)?;
        Ok((space, self.kept_policy(uri)?))
    }

    /// The policy of the group's space at `uri`, as kept: or
    /// `SpaceNotFound`.
    pub(crate) fn kept_policy(&self, uri: &str) -> Result<Policy, Error> {
        let policy = self.policy(uri).map_err(internal)?;
        policy.ok_or_else(not_found)
    }

    /// Whether `member`, holding `roles` under `grants`, may `op` (`update`,
    /// `delete`) the space under `policy`: by a role granting it across
    /// the group (`action`), or a grant in its policy.
    pub(crate) fn may_manage(
        &self,
        group: &str,
        member: &str,
        policy: &Policy,
        (roles, action, op): (&[String], &str, &str),
    ) -> Result<bool, Error> {
        Ok(self.may_do(group, member, action)? || policy.manages(roles, op))
    }

    /// Whether `member`, holding `roles`, sees the space under `policy`:
    /// they read it, or may change it.
    pub(crate) fn sees(
        &self,
        group: &str,
        member: &str,
        roles: &[String],
        policy: &Policy,
    ) -> Result<bool, Error> {
        let asked = (roles, "space.configure", "update");
        Ok(policy.can_read(roles) || self.may_manage(group, member, policy, asked)?)
    }

    /// Puts the space `body` names under the policy it asks for
    /// (`com.atproto.space.updateSpace`), as `acting`, for a member who
    /// may change it, and grants no more than they hold.
    ///
    /// Its checks run in atproto's order: the session's scope, the
    /// space's authority, the policy asked for, then the space as kept,
    /// before the member's roles.
    pub(crate) async fn update_space_as(&self, acting: &Acting, body: &Value) -> Result<(), Error> {
        described("com.atproto.space.updateSpace", body)?;
        let (group, member) = (&acting.grant.group, &acting.grant.member);
        self.active(group)?;
        let uri = body["space"].as_str().expect("its lexicon requires it");
        let space = space_ref(uri)?;
        scoped_to_manage(acting, &space, "update")?;
        governs(group, &space)?;
        let policy = checked_policy(self, group, &body["policy"])?;
        let now = self.kept_policy(uri)?;
        let (roles, grants) = self.standing(acting)?;
        let asked = (&roles[..], "space.configure", "update");
        if !self.may_manage(group, member, &now, asked)? {
            return Err(not_authorized("no role of yours may change this space"));
        }
        // The group's own two spaces hold the group itself, under the
        // host's own policy alone.
        if reserved(&space.kind) && policy["$type"] != POLICY {
            return Err(invalid(format!(
                "the meta and members spaces are kept under {POLICY}"
            )));
        }
        let next = self.policy_view(&policy, &space).map_err(internal)?;
        // Every member holds `member`, which reads the members space and
        // writes there in its own name: how members know the group and
        // each other, and take up their place. Nobody else reads it.
        let kept = grant_of(&next, "member");
        let fixed = kept.read && kept.write && !next.public_read;
        if uri == members_space(group) && !fixed {
            return Err(refused(
                "MembersSpaceFixed",
                "member reads and writes in the members space, and nobody else reads it",
            ));
        }
        escalates(group, &roles, &grants, &now, &next)?;
        let before = self.hosted_space(uri)?.policy;
        self.store.set_policy(uri, &policy).map_err(internal)?;
        // Another type of policy leaves its members behind; one that
        // publishes them or no longer does, publishes them or takes them
        // back, in the commit that publishes the policy again.
        let changed = before["$type"] != policy["$type"];
        let publish = publishes_members(&policy) && !changed;
        let mut members = Vec::new();
        if publishes_members(&before) != publish {
            let all = self.store.members(uri, "", u32::MAX).map_err(internal)?;
            members = member_writes(&all, publish);
        }
        if changed {
            self.store.ungrant_all(uri).map_err(internal)?;
        }
        self.publish(group, uri, &policy, (members, true)).await?;
        // The group is declared while anyone may read its face.
        if uri == meta_space(group) {
            self.declare(group, next.public_read).await?;
        }
        let hosted = self.hosted_space(uri)?;
        let pruned = self.prune_writers(uri, &hosted, None);
        pruned.map_err(internal)?;
        // An app's grant whose member reads it no more ends its reads.
        let ended = self.end_grant_reads(group).await;
        ended.map_err(internal)?;
        // Opened to anyone, or closed to those its policy names, or
        // changed otherwise.
        let done = match (now.public_read, next.public_read) {
            (false, true) => "opened",
            (true, false) => "closed",
            _ => "updated",
        };
        let logged = self.record(
            group,
            member,
            Some(&acting.grant.client_id),
            &format!("{done} space {uri}"),
        );
        logged.map_err(internal)
    }

    /// Ends the space `body` names (`com.atproto.space.deleteSpace`), as
    /// `acting`, for a member who may: out of the index, its syncers told,
    /// its authority's state and the group's own repo in it gone. What
    /// members wrote there is theirs, at their own PDSes.
    pub(crate) async fn delete_space_as(&self, acting: &Acting, body: &Value) -> Result<(), Error> {
        described("com.atproto.space.deleteSpace", body)?;
        let (group, member) = (&acting.grant.group, &acting.grant.member);
        self.active(group)?;
        let uri = body["space"].as_str().expect("its lexicon requires it");
        let (space, now) = self.own(group, uri)?;
        if reserved(&space.kind) {
            return Err(not_authorized(
                "the meta and members spaces come and go with the group",
            ));
        }
        if !acting.permissions.manages(&space, "delete") {
            return Err(missing(format!("space:{}?manage=delete", space.kind)));
        }
        let roles = self.roles(group, member).map_err(internal)?;
        let asked = (&roles[..], "space.delete", "delete");
        if !self.may_manage(group, member, &now, asked)? {
            return Err(not_authorized("no role of yours may end this space"));
        }
        self.unindex_space(group, uri).await?;
        self.end_space(group, uri).map_err(internal)?;
        let logged = self.record(
            group,
            member,
            Some(&acting.grant.client_id),
            &format!("deleted space {uri}"),
        );
        logged.map_err(internal)
    }

    /// Takes the repo `body` names out of the writer set of the space it
    /// names (`com.atproto.space.removeWriter`), as `acting`, for a member
    /// who may change the space. One not in the set changes nothing; one
    /// in it is tracked again by its next write the policy allows.
    pub(crate) fn remove_writer_as(&self, acting: &Acting, body: &Value) -> Result<(), Error> {
        let (group, member) = (&acting.grant.group, &acting.grant.member);
        self.active(group)?;
        let (uri, repo) = (text(body, "space")?, text(body, "repo")?);
        let space = space_ref(uri)?;
        if !syntax::is_did(repo) {
            return Err(invalid(format!("{repo} is no DID")));
        }
        scoped_to_manage(acting, &space, "update")?;
        governs(group, &space)?;
        let now = self.kept_policy(uri)?;
        let (roles, _) = self.standing(acting)?;
        let asked = (&roles[..], "space.configure", "update");
        if !self.may_manage(group, member, &now, asked)? {
            return Err(not_authorized("no role of yours may change this space"));
        }
        let removed = self.remove_writer(uri, repo).map_err(internal)?;
        if !removed {
            return Ok(());
        }
        let logged = self.record(
            group,
            member,
            Some(&acting.grant.client_id),
            &format!("removed writer {repo} from space {uri}"),
        );
        logged.map_err(internal)
    }
}

/// The grant `role` has in `policy`, or none at all.
fn grant_of(policy: &Policy, role: &str) -> PolicyGrant {
    let none = || PolicyGrant {
        role: role.into(),
        ..PolicyGrant::default()
    };
    policy.grant(role).cloned().unwrap_or_else(none)
}

/// The writes publishing each of `members` (DID, reading, writing) as the
/// authority's `com.atproto.memberspace.member`, or, `publish` false,
/// taking each back.
fn member_writes(members: &[(String, bool, bool)], publish: bool) -> Vec<Write> {
    let write = |(did, read, write): &(String, bool, bool)| {
        let (collection, rkey) = (MEMBER_RECORD.to_string(), did_rkey(did));
        match publish {
            true => Write::Update {
                collection,
                rkey,
                value: json!({"$type": MEMBER_RECORD, "read": read, "write": write}),
            },
            false => Write::Delete { collection, rkey },
        }
    };
    members.iter().map(write).collect()
}

/// Refuses a policy `next`, in place of `now`, by a holder of `roles`
/// under `grants`, that changes the grant of a role they may not assign,
/// adds a permission they do not hold, or grants reading or writing the
/// space (to a role, or reading to anyone) that they do not have there.
fn escalates(
    group: &str,
    roles: &[String],
    grants: &[Grant],
    now: &Policy,
    next: &Policy,
) -> Result<(), Error> {
    let union = can_assign(grants, roles, None);
    let mut mine = held(grants, roles);
    mine.extend(now.permissions(roles));
    let named: BTreeSet<&String> = now
        .grants
        .iter()
        .chain(&next.grants)
        .map(|g| &g.role)
        .collect();
    if next.public_read && !now.public_read && !now.can_read(roles) {
        return Err(not_authorized("you do not read this space, to let anyone"));
    }
    for role in named {
        let (before, after) = (grant_of(now, role), grant_of(next, role));
        if before == after {
            continue;
        }
        if !assigns(&union, role) {
            return Err(not_authorized(format!(
                "not yours to change: {role}'s grant"
            )));
        }
        if after.read && !before.read && !now.can_read(roles) {
            return Err(not_authorized("you do not read this space, to let others"));
        }
        if after.write && !before.write && !now.writes_own(roles) {
            return Err(not_authorized(
                "you do not write in this space, to let others",
            ));
        }
        let added = after
            .permissions
            .iter()
            .filter(|s| !before.permissions.contains(s));
        for scope in added {
            if !covers(&mine, scope, group) {
                return Err(not_authorized(format!(
                    "your roles do not hold {scope}, to give it"
                )));
            }
        }
    }
    Ok(())
}

/// `com.atproto.space.createSpace`, as the group.
pub async fn create_space(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Answer {
    let acting = host.acting(&headers, "POST", "/xrpc/com.atproto.space.createSpace")?;
    let uri = host.create_space_as(&acting, &body).await?;
    Ok(Json(json!({ "space": uri })))
}

/// `com.atproto.space.updateSpace`, as the group.
pub async fn update_space(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Answer {
    let acting = host.acting(&headers, "POST", "/xrpc/com.atproto.space.updateSpace")?;
    host.update_space_as(&acting, &body).await?;
    Ok(Json(json!({})))
}

/// `com.atproto.space.deleteSpace`, as the group.
pub async fn delete_space(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Answer {
    let acting = host.acting(&headers, "POST", "/xrpc/com.atproto.space.deleteSpace")?;
    // A space deleted already is so: nothing more to do or tell.
    if host.deleted_already(&acting, &body)? {
        return Ok(Json(json!({})));
    }
    host.delete_space_as(&acting, &body).await?;
    Ok(Json(json!({})))
}

/// `com.atproto.space.removeWriter`, as the group.
pub async fn remove_writer(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Answer {
    let acting = host.acting(&headers, "POST", "/xrpc/com.atproto.space.removeWriter")?;
    host.remove_writer_as(&acting, &body)?;
    Ok(Json(json!({})))
}

/// `com.atproto.space.getSpace`, as the group: a space and its policy, to
/// a session that reads it, for a member who reads it or may change it.
/// Its input is read before who asks, as atproto's queries read theirs.
pub async fn get_space(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let uri = param(&p, "space")?;
    let space = space_ref(uri)?;
    let acting = host.acting(&headers, "GET", "/xrpc/com.atproto.space.getSpace")?;
    let (group, member) = (&acting.grant.group, &acting.grant.member);
    scoped_to_read(&acting, &space)?;
    governs(group, &space)?;
    let policy = host.kept_policy(uri)?;
    let roles = host.roles(group, member).map_err(internal)?;
    if !host.sees(group, member, &roles, &policy)? {
        return Err(not_authorized("you do not read this space").into());
    }
    let kept = host.hosted_space(uri)?;
    Ok(Json(json!({"space": uri, "policy": kept.policy})))
}

/// `com.atproto.space.getDelegationToken`, as the group: a delegation
/// token the group signs, for the space's authority (this host) to give a
/// credential for, as a PDS gives one to an app signed in as its account.
/// For one of the group's spaces, to a session whose scope reads it, while
/// its member may read it themselves: so a session never reads more than
/// its member, at each credential. The token is kept as the grant's, so
/// what it buys ends with the grant, or with its member's reading.
pub async fn get_delegation_token(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let uri = param(&p, "space")?;
    let space = space_ref(uri)?;
    let path = "/xrpc/com.atproto.space.getDelegationToken";
    let acting = host.acting(&headers, "GET", path)?;
    let (group, member) = (&acting.grant.group, &acting.grant.member);
    let ours = space.authority == *group;
    if ours {
        host.own(group, uri)?;
    }
    if !acting.permissions.space(&space, None, "read") {
        return Err(missing(format!("space:{}?action=read", space.kind)).into());
    }
    // In its own space, a member who reads it themselves; in someone
    // else's, one who may act as the group anywhere, as it is let in there.
    let reads = match ours {
        true => host
            .member_reads(uri, &host.hosted_space(uri)?, member)
            .map_err(internal)?,
        false => host.may_issue(group, member)?,
    };
    if !reads {
        return Err(not_authorized("you do not read this space").into());
    }
    let account = host.store.account(group).map_err(internal)?;
    let account = account.ok_or_else(not_found)?;
    let (sub, aud) = (space.to_string(), space_host_aud(&space.authority));
    let make = Make {
        iss: group,
        sub: &sub,
        aud: Some(&aud),
        ..Make::default()
    };
    let token = space_auth::create(Kind::Delegation, &make, &account.signing, now());
    let token = token.map_err(internal)?;
    let (_, claims) = space_auth::parse(Kind::Delegation, &token).map_err(internal)?;
    let kept = host.store.delegated(
        &claims.jti,
        &acting.grant.id,
        claims.exp as i64,
        now() as i64,
    );
    kept.map_err(internal)?;
    Ok(Json(json!({ "token": token })))
}

/// `com.atproto.space.listSpaces`, as the group: each space it has a repo
/// in (as it has in each of its own, where it publishes the policy) that
/// the session reads and its member sees, of `spaceType` and under
/// `spaceDid` if asked, by URI, a page at a time. Each comes with the
/// group's repo there and, in its own, the space's revision.
pub async fn list_spaces(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let acting = host.acting(&headers, "GET", "/xrpc/com.atproto.space.listSpaces")?;
    let (group, member) = (&acting.grant.group, &acting.grant.member);
    let limit = page(&p, 50, 100)? as usize;
    let after = match p.get("cursor") {
        Some(c) => SpaceRef::parse(c)
            .map_err(|_| invalid_cursor())?
            .to_string(),
        None => String::new(),
    };
    let (kind, authority) = (p.get("spaceType"), p.get("spaceDid"));
    let roles = host.roles(group, member).map_err(internal)?;
    let invites = host.may_do(group, member, "invite")?;
    // Other accounts' spaces the group writes in, to a member who may act
    // as it anywhere; an inbox to one who may invite.
    let anywhere = host.may_issue(group, member)?;
    let repos = host.store.space_repos(group).map_err(internal)?;
    let mut spaces = Vec::new();
    for (uri, head) in repos.into_iter().filter(|(uri, _)| *uri > after) {
        let space = SpaceRef::parse(&uri).expect("a space the host keeps");
        let asked = kind.is_none_or(|k| *k == space.kind)
            && authority.is_none_or(|a| *a == space.authority);
        let policy = host.policy(&uri).map_err(internal)?;
        let policy = policy.filter(|_| space.authority == *group);
        let seen = match &policy {
            Some(policy) => host.sees(group, member, &roles, policy)?,
            None => anywhere || (invites && is_inbox(&space)),
        };
        if !(asked && seen && acting.permissions.space(&space, None, "read_self")) {
            continue;
        }
        let data = LtHash::from_state(&head.state).expect("a state the host wrote");
        let data = atproto::Value::Bytes(data.digest().to_vec()).to_json();
        let mut view = json!({"space": uri, "repoRev": head.rev, "data": data});
        let rev = match policy {
            Some(_) => host.store.space_rev(&uri).map_err(internal)?,
            None => None,
        };
        if let Some(rev) = rev {
            view["spaceRev"] = rev.into();
        }
        spaces.push(view);
        if spaces.len() == limit {
            break;
        }
    }
    // A full page may not be the end: a cursor to go on from.
    let last = spaces.last().filter(|_| spaces.len() == limit);
    let cursor = last.map(|s| s["space"].as_str().expect("a URI").to_string());
    Ok(Json(paged(json!({ "spaces": spaces }), cursor)))
}
