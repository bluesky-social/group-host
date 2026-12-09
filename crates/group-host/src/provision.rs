//! An app makes a group for someone and leaves with its own session on it.
//!
//! Two parties sign in. The person asking does, as for any of the host's
//! methods, with service auth from their own PDS, and becomes the group's
//! founder: found before the method's lexicon check reads the input, as
//! the reference checks who calls first. The app does, as at the token
//! endpoint: its client id and, if confidential, its assertion in the
//! body, and a DPoP proof, all three checked once the input is read, as
//! the client id and assertion are input. It must be one this host makes
//! groups for (`PROVISIONING_CLIENTS`). Everything is checked before the
//! group is made. Its session is then issued as a code exchange issues
//! one, narrowed to the founder's roles as an approval is, so from then
//! on it is an ordinary grant: refreshed at `/oauth/token`, listed among
//! the group's, revoked there.

use crate::Host;
use crate::group::{Made, NewGroup};
use crate::group_api::Member;
use crate::oauth::{OAuthError, new_tokens, token_response};
use crate::oauth_scope::concrete;
use crate::oauth_store::{Grant, Tokens};
use crate::schema::org::atgrp::internal::provision_group;
use crate::time::now_millis;
use crate::xrpc::internal;
use atproto::jose;
use atproto_server::Error;
use atproto_server::methods::Sent;
use axum::Extension;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use std::collections::HashMap;
use std::sync::Arc;

/// What a grant made this way is, as the group's grants list it.
pub const SOURCE: &str = "provisionGroup";

/// An OAuth failure, as this method's own: its code and why.
fn refused(e: OAuthError) -> Error {
    Error::new(e.status, e.error, e.description)
}

fn bad(error: &'static str, message: impl Into<String>) -> Error {
    Error::new(StatusCode::BAD_REQUEST, error, message)
}

/// Makes a group for the caller, its founder, and a session on it for the
/// app that asked.
pub async fn provision_group(
    State(host): State<Arc<Host>>,
    Extension(Member(founder)): Extension<Member>,
    headers: HeaderMap,
    Sent(input): Sent<provision_group::Input>,
) -> Result<provision_group::Output, Error> {
    let path = format!("/xrpc/{}", provision_group::NSID);
    let now = now_millis();
    let proof = host.dpop_proof(&headers, "POST", &path, None, now);
    let proof = proof.map_err(|e| host.refuse(e.error, e.description))?;
    let proof = proof.ok_or_else(|| host.refuse("invalid_dpop_proof", "DPoP proof required"))?;
    let client = host.client(&input.client_id, now).await.map_err(refused)?;
    let mut form = HashMap::new();
    for (value, key) in [
        (&input.client_assertion_type, "client_assertion_type"),
        (&input.client_assertion, "client_assertion"),
    ] {
        if let Some(v) = value {
            form.insert(key.to_string(), v.clone());
        }
    }
    let auth = host
        .authenticate_client(&client, &form, now)
        .await
        .map_err(refused)?;
    let trusted = &host.config.provisioning_clients;
    if !trusted.iter().any(|t| t == "*" || *t == client.id) {
        let said = format!("{} is not an app this host makes groups for", client.id);
        return Err(bad("UntrustedApp", said));
    }
    // What the app could be granted anywhere: what its metadata declares.
    let declared = client.metadata["scope"].as_str().unwrap_or_default();
    let requested: Vec<String> = input
        .scope
        .split(' ')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    let undeclared: Vec<&str> = requested
        .iter()
        .filter(|s| !declared.split(' ').any(|d| d == s.as_str()))
        .map(String::as_str)
        .collect();
    if !requested.iter().any(|s| s == "atproto") || !undeclared.is_empty() {
        let said = match undeclared.is_empty() {
            true => "the scope must include atproto".to_string(),
            false => format!("not in the app's client metadata: {}", undeclared.join(" ")),
        };
        return Err(bad("InvalidScope", said));
    }

    let stewards = input.stewards.into_iter().flatten();
    let new = NewGroup {
        handle: input.handle.to_string(),
        founder: founder.clone(),
        stewards: stewards.map(|s| s.did.to_string()).collect(),
        display_name: input.display_name,
        description: input.description,
        join_policy: input.join_policy,
        meta_public_read: input.meta_public_read,
    };
    let Made { did, meta, members } = host.create_group(&new).await?;
    let roles = host.roles(&did, &founder).map_err(internal)?;
    let sets = host.permission_sets(&requested).await;
    let granted = host.narrow(&did, &roles, &requested, &sets)?;
    let (access, refresh, access_expires, expires_at) = new_tokens(&auth, now);
    let tokens = Tokens {
        access_hash: &jose::sha256(&access),
        access_expires,
        refresh_hash: &jose::sha256(&refresh),
        expires_at,
    };
    let grant = Grant {
        id: format!("tok-{}", jose::random(16)),
        group: did.clone(),
        member: founder,
        client_id: client.id,
        client_auth: auth,
        scope: concrete(&granted, &did, &sets),
        dpop_jkt: proof.jkt,
        access_expires,
        expires_at,
        created_at: now,
        source: SOURCE.into(),
        used_at: None,
    };
    host.issue_grant(&grant, &tokens).map_err(refused)?;
    let session = token_response(&access, &refresh, &grant);
    Ok(provision_group::Output::new(
        atproto::lex::kept(&did)?,
        atproto::lex::kept(&meta)?,
        atproto::lex::kept(&members)?,
        session,
    ))
}
