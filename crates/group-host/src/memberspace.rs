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
use crate::api::{Params, invalid_cursor, page, paged, param};
use crate::group_spaces::{described, governs, scoped_to_manage, scoped_to_read, space_ref};
use crate::oauth_resource::{Acting, Refusal};
use crate::space_policy::{MEMBER, publishes_members};
use crate::xrpc::internal;
use atproto::syntax;
use atproto_server::Error;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

type Answer = Result<Json<Value>, Refusal>;

const PUT: &str = "com.atproto.memberspace.putMembers";
const REMOVE: &str = "com.atproto.memberspace.removeMembers";
const LIST: &str = "com.atproto.memberspace.listMembers";

impl Host {
    /// The group's memberspace at `uri`, as `acting` would change it:
    /// with `manage=update` in its scope, and a role that may change it.
    /// Else, in atproto's order, `ScopeMissing`, `NotAuthorized` for
    /// another account's space, `SpaceNotFound`; then `NotAuthorized` for
    /// a member whose roles may not, or, for a space under another
    /// policy, `PolicyMismatch`.
    fn changing_members(&self, acting: &Acting, uri: &str) -> Result<Value, Error> {
        let (group, member) = (&acting.grant.group, &acting.grant.member);
        self.active(group)?;
        let space = space_ref(uri)?;
        scoped_to_manage(acting, &space, "update")?;
        governs(group, &space)?;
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
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Answer {
    let acting = host.acting(&headers, "POST", &format!("/xrpc/{PUT}"))?;
    described(PUT, &body)?;
    let uri = body["space"].as_str().expect("its lexicon requires it");
    let policy = host.changing_members(&acting, uri)?;
    let mut members = BTreeMap::new();
    for m in body["members"].as_array().expect("its lexicon requires it") {
        let did = m["did"].as_str().expect("its lexicon requires it");
        members.insert(did.to_string(), (m["read"] == true, m["write"] == true));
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
    Ok(Json(json!({})))
}

/// `com.atproto.memberspace.removeMembers`, as the group: each DID on the
/// list taken off it and out of the writer set; any other left as it is.
pub async fn remove_members(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Answer {
    let acting = host.acting(&headers, "POST", &format!("/xrpc/{REMOVE}"))?;
    described(REMOVE, &body)?;
    let uri = body["space"].as_str().expect("its lexicon requires it");
    host.changing_members(&acting, uri)?;
    let mut gone = Vec::new();
    for did in body["dids"].as_array().expect("its lexicon requires it") {
        let did = did.as_str().expect("its lexicon requires it");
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
    Ok(Json(json!({})))
}

/// `com.atproto.memberspace.listMembers`, as the group: the members, by
/// DID, a page at a time, to a session that reads the space, for a member
/// who sees it. The cursor is the last member's DID on any page with one.
pub async fn list_members(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let uri = param(&p, "space")?;
    let space = space_ref(uri)?;
    let limit = page(&p, 100, 1000)?;
    let acting = host.acting(&headers, "GET", &format!("/xrpc/{LIST}"))?;
    let (group, member) = (&acting.grant.group, &acting.grant.member);
    scoped_to_read(&acting, &space)?;
    governs(group, &space)?;
    let policy = host.kept_policy(uri)?;
    let roles = host.roles(group, member).map_err(internal)?;
    if !host.sees(group, member, &roles, &policy)? {
        return Err(not_authorized("you do not read this space").into());
    }
    memberspace(host.hosted_space(uri)?.policy)?;
    let after = p.get("cursor").map_or("", String::as_str);
    if !after.is_empty() && !syntax::is_did(after) {
        return Err(invalid_cursor().into());
    }
    let members = host.store.members(uri, after, limit).map_err(internal)?;
    let cursor = members.last().map(|(did, ..)| did.clone());
    let members: Vec<Value> = members
        .into_iter()
        .map(|(did, read, write)| json!({"did": did, "read": read, "write": write}))
        .collect();
    Ok(Json(paged(json!({ "members": members }), cursor)))
}
