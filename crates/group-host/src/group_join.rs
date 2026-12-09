//! Joining a group: at once for one whose config says `open`, or for one
//! holding its invite; by a request someone holding `admit` decides on
//! for one that says `approval`; not without an invite for one that says
//! `invite`. A request is granted by writing the asker's membership as
//! the group (`member_writes.rs`), and turned down by `denyJoinRequest`.
//! Asking again, a member is answered with their membership, and one
//! whose request waits with that request.
//!
//! A request waits in the host, not in the group's records: who asks is
//! no member, and the members space is for members. Decided, it goes: a
//! request turned down looks the same as one never made, so its asker may
//! ask again and the group need not say.

use crate::Host;
use crate::api::invalid_cursor;
use crate::group::meta_space;
use crate::group_api::{Doer, Member, group_of};
use crate::group_invites::invite_uri;
use crate::group_members::Members;
use crate::rbac::NS;
use crate::schema::org::atgrp::internal::get_join_request;
use crate::schema::org::atgrp::{
    cancel_join_request, defs, deny_join_request, list_join_requests, request_join,
};
use crate::store::JoinRequest;
use crate::time::now_millis;
use crate::xrpc::internal;
use atproto::lex::{kept, typed};
use atproto_server::Error;
use atproto_server::lexicon::Params;
use atproto_server::methods::Sent;
use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use std::sync::Arc;

fn bad(error: &'static str, message: impl Into<String>) -> Error {
    Error::new(StatusCode::BAD_REQUEST, error, message)
}

fn no_request() -> Error {
    bad("JoinRequestNotFound", "no request from them is waiting")
}

/// A request as the lexicons' `joinRequest` has it.
pub(crate) fn join_request(r: &JoinRequest) -> Result<defs::JoinRequest, Error> {
    let at = atproto::format::Datetime::from_millis(r.created_at);
    let mut view = defs::JoinRequest::new(kept(&r.did)?, at);
    view.message = r.message.clone();
    Ok(view)
}

/// `did` admitted to `group` with its default roles, a request they made
/// before waiting no more: the answer, naming their membership.
async fn admitted(members: &Members<'_>, did: &str) -> Result<request_join::Output, Error> {
    let roles = members.default_roles()?;
    let membership = members.put_membership(did, &roles).await?;
    let decided = members.host.store.decide(&members.group, did);
    decided.map_err(internal)?;
    let mut out = request_join::Output::new("admitted".into());
    out.membership = Some(typed(membership)?);
    Ok(out)
}

/// Asks to join: admitted at once to a group open to all, queued for one
/// that approves its members, refused without an invite for one that
/// invites them. An invite admits them whatever the policy. A member is
/// answered with their membership; one whose request waits, in a group
/// that is not open, with that request.
pub async fn request_join(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<request_join::Input>,
) -> Result<request_join::Output, Error> {
    host.spend(&crate::limits::JOINS, &me, 1)?;
    let group = input.group.as_str();
    group_of(&host, group)?;
    host.active(group)?;
    let members = Members::of(&host, group)?;
    if let Some(membership) = members.membership_ref(&me)? {
        let mut out = request_join::Output::new("admitted".into());
        out.membership = Some(typed(membership)?);
        return Ok(out);
    }
    let waiting = host.waiting_invite(group, &me).await?;
    if let Some(named) = &input.invite
        && waiting
            .as_ref()
            .is_none_or(|w| invite_uri(w) != named.as_str())
    {
        return Err(bad(
            "InvalidInvite",
            "that invite is not one from this group to you, waiting",
        ));
    }
    // An invite is pre-approval: redeemed, whatever the policy. It is
    // taken back once they are a member, so a membership not written
    // leaves it waiting.
    if let Some(invite) = waiting {
        let answer = admitted(&members, &me).await?;
        host.take_back(&invite).await?;
        return Ok(answer);
    }
    let config = host
        .group_record(group, &meta_space(group), &format!("{NS}.config"), "self")
        .map_err(internal)?
        .unwrap_or_default();
    if config["joinPolicy"] == "open" {
        return admitted(&members, &me).await;
    }
    let pending = |asked: Option<JoinRequest>| {
        let mut out = request_join::Output::new("pending".into());
        out.request = Some(join_request(&asked.expect("a request waiting"))?);
        Ok(out)
    };
    let asked = host.store.asked(group, &me).map_err(internal)?;
    if asked.is_some() {
        return pending(asked);
    }
    if config["joinPolicy"] == "invite" {
        return Err(bad("JoinClosed", "this group joins by invite"));
    }
    host.store
        .ask(group, &me, input.message.as_deref(), now_millis())
        .map_err(internal)?;
    let asked = host.store.asked(group, &me).map_err(internal)?;
    pending(asked)
}

/// The caller's own request to join, while it waits.
pub async fn get_join_request(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<get_join_request::Params>,
) -> Result<get_join_request::Output, Error> {
    let group = p.group.as_str();
    group_of(&host, group)?;
    let asked = host.store.asked(group, &me).map_err(internal)?;
    let mut out = get_join_request::Output::new();
    out.request = asked.as_ref().map(join_request).transpose()?;
    Ok(out)
}

/// The requests waiting to join, newest first, for one holding `admit`,
/// or an app signed in as the group with its `rpc:` scope.
pub async fn list_join_requests(
    State(host): State<Arc<Host>>,
    Extension(doer): Extension<Doer>,
    Params(p): Params<list_join_requests::Params>,
) -> Result<list_join_requests::Output, Error> {
    let lxm = list_join_requests::NSID;
    let asked = p.group.as_ref().map(|g| g.as_str());
    let (group, _) = doer.doing(&host, lxm, asked, "admit")?;
    let limit = u32::try_from(p.limit).expect("the lexicon bounds it");
    let before = match p.cursor {
        None => None,
        Some(c) => Some(c.parse::<i64>().map_err(|_| invalid_cursor())?),
    };
    let waiting = host.store.asking(&group, before, limit).map_err(internal)?;
    let cursor = waiting
        .last()
        .filter(|_| waiting.len() == limit as usize)
        .map(|r| r.seq.to_string());
    let requests = waiting.iter().map(join_request);
    let mut out = list_join_requests::Output::new(requests.collect::<Result<_, _>>()?);
    out.cursor = cursor;
    Ok(out)
}

/// Turns down one who asked, for one holding `admit`, or an app signed in
/// as the group with its `rpc:` scope. They may ask again.
pub async fn deny_join_request(
    State(host): State<Arc<Host>>,
    Extension(doer): Extension<Doer>,
    Sent(input): Sent<deny_join_request::Input>,
) -> Result<(), Error> {
    let lxm = deny_join_request::NSID;
    let asked = input.group.as_ref().map(|g| g.as_str());
    let (group, _) = doer.doing(&host, lxm, asked, "admit")?;
    let decided = host.store.decide(&group, input.member.as_str());
    if !decided.map_err(internal)? {
        return Err(no_request());
    }
    Ok(())
}

/// Withdraws the caller's own request to join.
pub async fn cancel_join_request(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<cancel_join_request::Input>,
) -> Result<(), Error> {
    let group = input.group.as_str();
    group_of(&host, group)?;
    if !host.store.decide(group, &me).map_err(internal)? {
        return Err(no_request());
    }
    Ok(())
}
