//! A group's handle on a domain of its own.
//!
//! A group starts with a handle under `HANDLE_DOMAIN`, which is also its
//! address, kept for it whatever handle it takes. It may take a handle on a domain of
//! its own instead, once the domain names it (by its `_atproto` DNS record
//! or its `/.well-known/atproto-did`, as any handle is resolved): the
//! handle is then its name everywhere, and goes with it to another host.
//! The address stays. Under the host's domain a group may take only its
//! own address back, so no group takes another's.

use crate::Host;
use crate::group_api::{Member, group_of};
use crate::group_config::forbidden;
use crate::repo::identity;
use crate::schema::org::atgrp::internal::{check_group_handle, update_group_handle};
use crate::time::now_millis;
use crate::xrpc::internal;
use atproto::lex::kept;
use atproto::plc::Signed;
use atproto::syntax;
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

/// The address of `group`, once `me` may configure it.
fn configurable(host: &Host, group: &str, me: &str) -> Result<String, Error> {
    group_of(host, group)?;
    if !host.may_configure(group, me)? {
        return Err(forbidden());
    }
    let address = host.store.address(group).map_err(internal)?;
    Ok(address.expect("a group has an address"))
}

/// The handle a group could take, as the host reads it: refused when it
/// never could.
fn wanted(host: &Host, group: &str, address: &str, asked: &str) -> Result<String, Error> {
    let handle = asked.trim().trim_start_matches('@').to_ascii_lowercase();
    if !syntax::is_handle(&handle) {
        return Err(bad("InvalidHandle", format!("{handle} is no handle")));
    }
    let domain = host.config.handle_domain.trim_start_matches('.');
    let under = handle == domain || handle.ends_with(&host.config.handle_domain);
    if under && handle != address {
        return Err(bad(
            "UnsupportedDomain",
            format!("under {domain}, a group may have only its own address, {address}"),
        ));
    }
    let holder = host.store.account(&handle).map_err(internal)?;
    if holder.is_some_and(|a| a.did != group && a.handle == handle) {
        return Err(bad(
            "HandleNotAvailable",
            "another account here has that handle",
        ));
    }
    Ok(handle)
}

/// The DID `handle` names now: the group, for its own address.
async fn named(host: &Host, group: &str, address: &str, handle: &str) -> Option<String> {
    if handle == address {
        return Some(group.to_string());
    }
    // Asked again, not as kept: its owner may have just pointed it here.
    host.identity.forget(handle);
    host.identity.resolve_handle(handle).await.ok()
}

/// Whether a domain is ready to be the group's handle. Changes nothing.
pub async fn check_group_handle(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<check_group_handle::Params>,
) -> Result<check_group_handle::Output, Error> {
    let group = p.group.as_str();
    let address = configurable(&host, group, &me)?;
    let handle = wanted(&host, group, &address, &p.handle)?;
    let did = named(&host, group, &address, &handle).await;
    let ready = did.as_deref() == Some(group);
    let mut out = check_group_handle::Output::new(kept(&handle)?, ready);
    out.did = did.as_deref().map(kept).transpose()?;
    Ok(out)
}

/// Gives the group a handle on a domain that names it, or its own address
/// back: the host holds it, its `did:plc` names it, then the relays hear.
pub async fn update_group_handle(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<update_group_handle::Input>,
) -> Result<update_group_handle::Output, Error> {
    let group = input.group.as_str();
    let address = configurable(&host, group, &me)?;
    let handle = wanted(&host, group, &address, input.handle.as_str())?;
    let current = host.store.account(group).map_err(internal)?;
    let before = current.map(|a| a.handle).unwrap_or_default();
    if before == handle {
        return Ok(update_group_handle::Output::new(kept(&handle)?));
    }
    host.spend(&crate::limits::HANDLES, group, 1)?;
    if named(&host, group, &address, &handle).await.as_deref() != Some(group) {
        return Err(bad(
            "NotPointing",
            format!(
                "{handle} does not name this group yet: its _atproto record should say did={group}"
            ),
        ));
    }
    // One change to the group's identity at a time.
    let turn = host.plc.turn().await;
    let last = host.plc.last_op(group).await.map_err(internal)?;
    let Signed::Update { op, .. } = &last else {
        return Err(bad("NotController", "the group's DID is ended"));
    };
    let ours = host.secrets.rotation.public().did_key();
    if !op.rotation_keys.contains(&ours) {
        return Err(bad(
            "NotController",
            "this host no longer holds a rotation key for the group",
        ));
    }
    let mut next = op.clone();
    next.also_known_as = vec![format!("at://{handle}")];
    let signed = next.sign(Some(last.cid()), &host.secrets.rotation);
    // The host holds the handle first, so the directory never names one
    // the host refuses: taken here meanwhile, the database's unique handle
    // refuses it. The directory refusing, the host puts its handle back.
    let held = host.store.set_handle(group, &handle, &[]);
    held.map_err(internal)?;
    let published = host.plc.publish(group, &signed).await;
    if let Err(e) = published {
        let back = host.store.set_handle(group, &before, &[]);
        back.map_err(internal)?;
        return Err(crate::plc::not_published(e));
    }
    drop(turn);
    // Until the directory names it, the relays are not told.
    let set = host
        .store
        .set_handle(group, &handle, &[identity(group, &handle)]);
    set.map_err(internal)?;
    // The group was served at the old handle's domain, checked to reach
    // here; the new one isn't, so the group goes back to its address.
    let undomain = host.store.set_domain(group, None, now_millis());
    undomain.map_err(internal)?;
    host.announce();
    Ok(update_group_handle::Output::new(kept(&handle)?))
}
