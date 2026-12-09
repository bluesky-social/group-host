//! Switching a group off, back on, and deleting it, as `lifecycle.rs`
//! does to its account.
//!
//! While a group is on, who may do each is who holds `group.configure`;
//! while it is off nothing can read its memberships, so it is who held it
//! when it was switched off, kept then.

use crate::Host;
use crate::group_api::{Member, group_of};
use crate::group_config::forbidden;
use crate::schema::org::atgrp::internal::{activate_group, deactivate_group, delete_group};
use crate::xrpc::internal;
use atproto_server::Error;
use atproto_server::methods::Sent;
use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use std::sync::Arc;

fn bad(error: &'static str, message: &str) -> Error {
    Error::new(StatusCode::BAD_REQUEST, error, message)
}

/// Whether `me` may switch `group` back on or delete it: by its records
/// while it is on, by who held `group.configure` when it went off while
/// it is off.
fn steward(host: &Host, group: &str, me: &str) -> Result<(), Error> {
    group_of(host, group)?;
    let may = match host.deactivation(group)? {
        Some(off) => off.stewards.iter().any(|s| s == me),
        None => host.may_configure(group, me)?,
    };
    if may { Ok(()) } else { Err(forbidden()) }
}

/// Switches a group off: nothing reads its spaces or writes as it until a
/// steward of now switches it back on.
pub async fn deactivate_group(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<deactivate_group::Input>,
) -> Result<deactivate_group::Output, Error> {
    let group = input.group.as_str();
    steward(&host, group, &me)?;
    // Read before it goes dark: afterwards nothing can read them.
    let stewards = host.configurers(group)?;
    // Off already, or off by another meanwhile: the store says.
    let done = host.deactivate_account(group, &me, &stewards);
    match done.map_err(internal)? {
        true => Ok(deactivate_group::Output::new()),
        false => Err(bad(
            "AlreadyDeactivated",
            "the group is switched off already",
        )),
    }
}

/// Switches a group back on, for one who could switch it off.
pub async fn activate_group(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<activate_group::Input>,
) -> Result<activate_group::Output, Error> {
    let group = input.group.as_str();
    steward(&host, group, &me)?;
    // On already, or on by another meanwhile: the store says.
    match host.activate_account(group).map_err(internal)? {
        true => Ok(activate_group::Output::new()),
        false => Err(bad("NotDeactivated", "the group is not switched off")),
    }
}

/// Deletes a group: its DID is ended; its account, repos and spaces here
/// go, and what the host keeps of them; the services syncing its spaces
/// are told. The directory refusing, the group stays, to be deleted
/// again. They are told first, while the host still knows where: best
/// effort, and nothing kept to try again, as the group goes with its
/// spaces; so a delete that then fails has told them of one that did not
/// happen, and they find it again when they next authorize. What members
/// wrote in its spaces is theirs, at their own PDSes.
pub async fn delete_group(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<delete_group::Input>,
) -> Result<delete_group::Output, Error> {
    let group = input.group.as_str();
    steward(&host, group, &me)?;
    host.tell_spaces_deleted(group).map_err(internal)?;
    let tombstoned = host.delete_account(group).await.map_err(internal)?;
    let mut out = delete_group::Output::new();
    out.tombstoned = Some(tombstoned);
    Ok(out)
}
