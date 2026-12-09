//! A memberspace's member list, as a group keeps it through atproto's own
//! methods (`com.atproto.memberspace.putMembers`, `removeMembers`,
//! `listMembers`), by a session as the group: each member a DID, reading,
//! writing, or both. Changing it takes `manage=update` in the session's
//! scope and a role that may change the space, as `updateSpace` does;
//! listing it, a scope that reads the space and a member who sees it.
//!
//! A member let write no more, or taken off, leaves the writer set; one
//! not on the list is let write only if the policy lets anyone. Where the
//! policy publishes its members, each change is published as one commit
//! of the group's repo in the space.

use crate::Host;
use crate::api::invalid_cursor;
use crate::group_spaces::{governs, scoped_to_manage, scoped_to_read};
use crate::oauth_resource::Acting;
use crate::schema::com::atproto::memberspace::{defs, list_members, put_members, remove_members};
use crate::space_api::space_of;
use crate::space_policy::{MEMBER, publishes_members};
use crate::xrpc::internal;
use atproto::format::SpaceRefString;
use atproto::lex::kept;
use atproto::syntax;
use atproto_server::Error;
use atproto_server::lexicon::Params;
use atproto_server::methods::Sent;
use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

impl Host {
    /// The group's memberspace at `uri`, as `acting` would change it:
    /// with `manage=update` in its scope, and a role that may change it.
    /// Else, in atproto's order, `ScopeMissing`, `NotAuthorized` for
    /// another account's space, `SpaceNotFound`; then `NotAuthorized` for
    /// a member whose roles may not, or, for a space under another
    /// policy, `PolicyMismatch`.
    fn changing_members(&self, acting: &Acting, uri: &SpaceRefString) -> Result<Value, Error> {
        let (group, member) = (&acting.grant.group, &acting.grant.member);
        self.active(group)?;
        let space = space_of(uri)?;
        let uri = uri.as_str();
        scoped_to_manage(acting, space, "update")?;
        governs(group, space)?;
        let now = self.kept_policy(uri)?;
        let roles = self.roles(group, member).map_err(internal)?;
        let asked = (&roles[..], "space.configure", "update");
        if !self.may_manage(group, member, &now, asked)? {
            return Err(not_authorized("no role of yours may change this space"));
        }
        memberspace(self.hosted_space(uri)?.policy)
    }
}

fn not_authorized(message: &str) -> Error {
    Error::new(StatusCode::FORBIDDEN, "NotAuthorized", message.to_string())
}

/// `policy`, if a memberspace's: else `PolicyMismatch`.
fn memberspace(policy: Value) -> Result<Value, Error> {
    match policy["$type"] == MEMBER {
        true => Ok(policy),
        false => Err(Error::new(
            StatusCode::BAD_REQUEST,
            "PolicyMismatch",
            "the space is no memberspace",
        )),
    }
}

/// `com.atproto.memberspace.putMembers`, as the group: each member put
/// on the list, or their reading and writing replaced, the last of a DID
/// given twice counting.
pub async fn put_members(
    State(host): State<Arc<Host>>,
    Extension(acting): Extension<Acting>,
    Sent(input): Sent<put_members::Input>,
) -> Result<(), Error> {
    let policy = host.changing_members(&acting, &input.space)?;
    let uri = input.space.as_str();
    let mut members = BTreeMap::new();
    for m in input.members {
        members.insert(String::from(m.did), (m.read, m.write));
    }
    let mut put = Vec::new();
    for (did, (read, write)) in members {
        host.store.grant(uri, &did, read, write).map_err(internal)?;
        if !write {
            host.remove_writer(uri, &did).map_err(internal)?;
        }
        put.push((did, read, write));
    }
    let group = &acting.grant.group;
    if publishes_members(&policy) {
        host.publish_members(group, uri, &put, true).await?;
    }
    host.record(
        group,
        &acting.grant.member,
        Some(&acting.grant.client_id),
        &format!("put members of space {uri}"),
    )
    .map_err(internal)?;
    Ok(())
}

/// `com.atproto.memberspace.removeMembers`, as the group: each DID on the
/// list taken off it and out of the writer set; any other left as it is.
pub async fn remove_members(
    State(host): State<Arc<Host>>,
    Extension(acting): Extension<Acting>,
    Sent(input): Sent<remove_members::Input>,
) -> Result<(), Error> {
    host.changing_members(&acting, &input.space)?;
    let uri = input.space.as_str();
    let mut gone = Vec::new();
    for did in &input.dids {
        let did = did.as_str();
        let Some((read, write)) = host.store.granted(uri, did).map_err(internal)? else {
            continue;
        };
        host.store.ungrant(uri, did).map_err(internal)?;
        host.remove_writer(uri, did).map_err(internal)?;
        gone.push((did.to_string(), read, write));
    }
    let group = &acting.grant.group;
    host.publish_members(group, uri, &gone, false).await?;
    host.record(
        group,
        &acting.grant.member,
        Some(&acting.grant.client_id),
        &format!("removed members of space {uri}"),
    )
    .map_err(internal)?;
    Ok(())
}

/// `com.atproto.memberspace.listMembers`, as the group: the members, by
/// DID, a page at a time, to a session that reads the space, for a member
/// who sees it. The cursor is the last member's DID on any page with one.
pub async fn list_members(
    State(host): State<Arc<Host>>,
    Extension(acting): Extension<Acting>,
    Params(p): Params<list_members::Params>,
) -> Result<list_members::Output, Error> {
    let space = space_of(&p.space)?;
    let uri = p.space.as_str();
    // 1 to 1000, as its lexicon holds it.
    let limit = p.limit as u32;
    let (group, member) = (&acting.grant.group, &acting.grant.member);
    scoped_to_read(&acting, space)?;
    governs(group, space)?;
    let policy = host.kept_policy(uri)?;
    let roles = host.roles(group, member).map_err(internal)?;
    if !host.sees(group, member, &roles, &policy)? {
        return Err(not_authorized("you do not read this space"));
    }
    memberspace(host.hosted_space(uri)?.policy)?;
    let after = p.cursor.as_deref().unwrap_or_default();
    if !after.is_empty() && !syntax::is_did(after) {
        return Err(invalid_cursor());
    }
    let members = host.store.members(uri, after, limit).map_err(internal)?;
    let cursor = members.last().map(|(did, ..)| did.clone());
    let mut views = Vec::with_capacity(members.len());
    for (did, read, write) in &members {
        views.push(defs::Member::new(kept(did)?, *read, *write));
    }
    let mut out = list_members::Output::new(views);
    out.cursor = cursor;
    Ok(out)
}
