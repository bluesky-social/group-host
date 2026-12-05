//! A group's spaces as archives, as atproto's own methods carry a space
//! from one host to another: a space's state, its policy, members and
//! writer set (`com.atproto.space.exportSpaceMeta`, `importSpaceMeta`),
//! and the group's repo in one of its spaces (`importRepo`; `getRepo`
//! reads it out). Reading a space's state takes a scope that reads it and
//! a member who sees it; bringing one in, a scope that makes and changes
//! the space or writes anything there, and a member whose roles hold
//! `group.configure`, as moving the group does.
//!
//! What comes in replaces what was kept, as it came: the space's state
//! as the archive says, nothing published; the group's repo there in
//! place of the one before, less any record this host would not keep, and
//! the space's policy published again as it says. A space comes before
//! the group's repo in it.

use crate::Host;
use crate::api::{Params, invalid, param};
use crate::group::{members_space, meta_space};
use crate::import_space::{ARCHIVE_AT_MOST, star_writes};
use crate::migration::{space_meta, star_answer};
use crate::oauth_resource::{Acting, Refusal};
use crate::token_writes::missing;
use crate::xrpc::{internal, read_body};
use atproto::space::{SpaceRef, read_space_meta, read_star};
use atproto_server::Error;
use axum::Json;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};
use std::sync::Arc;

/// The type of a STAR archive.
const STAR: &str = "application/vnd.dasl.star";

fn bad(error: &'static str, message: impl Into<String>) -> Error {
    Error::new(StatusCode::BAD_REQUEST, error, message)
}

fn not_authorized(message: &str) -> Error {
    Error::new(StatusCode::FORBIDDEN, "NotAuthorized", message.to_string())
}

/// `com.atproto.space.exportSpaceMeta`, as the group: the state of one of
/// its spaces as a space meta archive (`atproto-space-meta`), its writer
/// set whole, the group too.
pub async fn export_space_meta(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Result<Response, Refusal> {
    let acting = host.acting(&headers, "GET", "/xrpc/com.atproto.space.exportSpaceMeta")?;
    let (group, member) = (&acting.grant.group, &acting.grant.member);
    let uri = param(&p, "space")?;
    let (space, policy) = host.own(group, uri)?;
    if !acting.permissions.space(&space, None, "read_self") {
        return Err(missing(format!("space:{}?action=read_self", space.kind)).into());
    }
    let roles = host.roles(group, member).map_err(internal)?;
    if !host.sees(group, member, &roles, &policy)? {
        return Err(not_authorized("you do not read this space").into());
    }
    let hosted = host.hosted_space(uri)?;
    Ok(star_answer(space_meta(&host, uri, &hosted, true)?))
}

/// The body of a request that brings an archive in, once it says it is
/// one, read whole.
async fn archive(headers: &HeaderMap, body: Body) -> Result<axum::body::Bytes, Error> {
    let kind = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok());
    let kind = kind.and_then(|k| k.split(';').next()).map(str::trim);
    if !kind.is_some_and(|k| k.eq_ignore_ascii_case(STAR)) {
        return Err(invalid(format!("an archive comes as {STAR}")));
    }
    read_body(body, ARCHIVE_AT_MOST, "PayloadTooLarge").await
}

impl Host {
    /// Whether `acting`'s member may bring a space in as the group: the
    /// group switched on, and their roles holding `group.configure`.
    fn bringing(&self, acting: &Acting) -> Result<(), Error> {
        let (group, member) = (&acting.grant.group, &acting.grant.member);
        self.active(group)?;
        match self.may_do(group, member, "group.configure")? {
            true => Ok(()),
            false => Err(not_authorized("no role of yours may bring a space in")),
        }
    }
}

/// A refusal of a space meta archive, named as atproto's methods name it.
fn as_meta(e: Error) -> Error {
    match &*e.error {
        "InvalidArchive" => bad("InvalidSpaceMeta", e.message),
        "SpaceReserved" => invalid(e.message),
        _ => e,
    }
}

/// `com.atproto.space.importSpaceMeta`, as the group: one of its spaces
/// as a space meta archive has it, its policy, members and writer set,
/// in place of what was kept, or made again; but for the group's own two
/// spaces, which come with it.
pub async fn import_space_meta(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, Refusal> {
    let acting = host.acting(&headers, "POST", "/xrpc/com.atproto.space.importSpaceMeta")?;
    let bytes = archive(&headers, body).await?;
    let meta = read_space_meta(&bytes).map_err(|e| bad("InvalidSpaceMeta", e.to_string()))?;
    let group = &acting.grant.group;
    let space = SpaceRef::parse(&meta.space).expect("a space the archive's reader checked");
    if space.authority != *group {
        return Err(not_authorized("that space is not the group's").into());
    }
    for op in ["create", "update"] {
        if !acting.permissions.manages(&space, op) {
            return Err(missing(format!("space:{}?manage={op}", space.kind)).into());
        }
    }
    host.bringing(&acting)?;
    let uri = host.take_space_meta(group, meta, true).map_err(as_meta)?;
    let logged = host.record(
        group,
        &acting.grant.member,
        Some(&acting.grant.client_id),
        &format!("brought space {uri}"),
    );
    logged.map_err(internal)?;
    Ok(Json(json!({})))
}

/// `com.atproto.space.importRepo`, as the group: its repo in a space, its
/// own or another account's, as a STAR archive has it, once its records
/// are what its commit says, in place of the one kept, a new commit with
/// its log starting over; in a space of the group's own, which must be
/// here, its policy published again as it says.
pub async fn import_repo(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, Refusal> {
    let acting = host.acting(&headers, "POST", "/xrpc/com.atproto.space.importRepo")?;
    let bytes = archive(&headers, body).await?;
    let (commit, records) = read_star(&bytes).map_err(|e| bad("InvalidRepoFile", e.to_string()))?;
    let (writes, whole) = star_writes(&commit, &records);
    if !whole {
        return Err(bad(
            "InvalidRepoFile",
            "its records are not what its commit says",
        )
        .into());
    }
    let group = &acting.grant.group;
    if commit.repo != *group {
        return Err(bad("RepoMismatch", "that repo is not the group's").into());
    }
    // The group's own two spaces hold the group itself: never replaced whole.
    if [meta_space(group), members_space(group)].contains(&commit.space) {
        return Err(invalid(format!("{} is the group's own, made with it", commit.space)).into());
    }
    let space = SpaceRef::parse(&commit.space).expect("a space the archive's reader checked");
    for action in ["read", "create", "update", "delete"] {
        if !acting.permissions.space(&space, Some("*"), action) {
            return Err(
                missing(format!("space:{}?collection=*&action={action}", space.kind)).into(),
            );
        }
    }
    host.bringing(&acting)?;
    let uri = commit.space.clone();
    // A space of the group's own comes before its repo in it, its policy
    // published again with it; another's is the group's repo alone.
    let policy = match space.authority == *group {
        true => {
            let hosted = host.store.space(&uri).map_err(internal)?;
            let hosted = hosted.ok_or_else(|| {
                bad(
                    "SpaceNotFound",
                    "no space of the group's: its space comes before its repo",
                )
            })?;
            Some(hosted.policy)
        }
        false => None,
    };
    let held = records.keys().map(String::as_str).collect();
    host.keep_space_repo(group, commit, (writes, &held), true)?;
    if let Some(policy) = policy {
        // The policy as it says, whatever the repo held.
        host.publish_policy(group, &uri, &policy).await?;
    }
    let logged = host.record(
        group,
        &acting.grant.member,
        Some(&acting.grant.client_id),
        &format!("brought its repo in space {uri}"),
    );
    logged.map_err(internal)?;
    Ok(Json(json!({})))
}
