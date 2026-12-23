//! Signing an app in as a group, from the member's side: the console's
//! approval page reads the request, the member picks the group, and
//! approves or declines. The member is whoever signed the service auth,
//! their own PDS vouching for them, so who signed an app in is never a
//! guess, and the grant is theirs: it ends when they are put out.

use crate::Host;
use crate::group::{did_rkey, meta_space};
use crate::group_api::{Member, group_of};
use crate::mcp;
use crate::oauth_scope::{SpaceScope, concrete, set_of};
use crate::oauth_store::Request;
use crate::permission_sets::Sets;
use crate::rbac::{INTERNAL, NS};
use crate::schema::org::atgrp::internal::{
    approve_authorization, decline_authorization, get_authorization,
};
use crate::scopes::separate_management;
use crate::time::now_millis;
use crate::xrpc::internal;
use atproto::lex::{kept, typed};
use atproto_server::Error;
use atproto_server::lexicon::Params;
use atproto_server::methods::Sent;
use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

fn expired() -> Error {
    Error::new(
        StatusCode::BAD_REQUEST,
        "ExpiredRequest",
        "this sign-in request has expired; go back to the app and try again",
    )
}

fn forbidden(message: impl Into<String>) -> Error {
    Error::new(StatusCode::FORBIDDEN, "Forbidden", message)
}

fn pending(host: &Host, request_uri: &str) -> Result<Request, Error> {
    let found = host.pending_request(request_uri).map_err(internal)?;
    found.ok_or_else(expired)
}

fn requested(request: &Request) -> Vec<String> {
    let scope = request.parameters["scope"].as_str().unwrap_or_default();
    scope.split(' ').map(String::from).collect()
}

fn objects(field: &str, items: &[String]) -> Value {
    items.iter().map(|i| json!({ field: i })).collect()
}

impl Host {
    /// The group an app named in its `login_hint`, by handle or DID, if
    /// it is one here and switched on.
    fn named_group(&self, request: &Request) -> Result<Option<String>, Error> {
        let Some(hint) = request.parameters["login_hint"].as_str() else {
            return Ok(None);
        };
        let hint = hint.trim_start_matches("at://").trim_start_matches('@');
        let account = self.store.account(&hint.to_lowercase());
        let did = account.map_err(internal)?.map(|a| a.did);
        let did = did.filter(|d| group_of(self, d).is_ok() && self.active(d).is_ok());
        Ok(did)
    }

    /// The groups here, switched on, where `member` holds a role: those
    /// whose own members space holds a membership naming them.
    pub(crate) fn groups_of(&self, member: &str) -> Result<Vec<String>, Error> {
        let path = format!("{NS}.membership/{}", did_rkey(member));
        let holding = self
            .store
            .own_space_holding(&format!("{NS}.members"), &path);
        let mut groups = Vec::new();
        for did in holding.map_err(internal)? {
            let roles = self.roles(&did, member).map_err(internal)?;
            if group_of(self, &did).is_ok() && self.active(&did).is_ok() && !roles.is_empty() {
                groups.push(did);
            }
        }
        Ok(groups)
    }

    /// A group as the approval page shows it to `member`: what of its
    /// about record they may read, their roles, and what the app would
    /// get, other apps' permission sets read as `sets` holds them.
    pub(crate) fn offered(
        &self,
        group: &str,
        member: &str,
        requested: &[String],
        sets: &Sets,
    ) -> Result<Value, Error> {
        let handle = group_of(self, group)?;
        let roles = self.roles(group, member).map_err(internal)?;
        let granted = match roles.is_empty() {
            true => Vec::new(),
            false => self.narrow(group, &roles, requested, sets)?,
        };
        let withheld: Vec<String> = requested
            .iter()
            .flat_map(|s| separate_management(s))
            .filter(|s| !granted.contains(s))
            .collect();
        let mut view = json!({
            "did": group,
            "handle": handle,
            "roles": objects("role", &roles),
            "granted": objects("scope", &granted),
            "withheld": objects("scope", &withheld),
        });
        let meta = meta_space(group);
        if self.reads_space(&meta, &roles)? {
            let profile = self.group_record(group, &meta, &format!("{NS}.about"), "self");
            let profile = profile.map_err(internal)?.unwrap_or_default();
            if let Some(name) = profile.get("displayName") {
                view["displayName"] = name.clone();
            }
            if let Some(cid) = profile["avatar"]["ref"]["$link"].as_str() {
                // Read as any file in the space is, by whoever may.
                let url = reqwest::Url::parse_with_params(
                    &format!("{}/xrpc/{INTERNAL}.getSpaceBlob", self.config.public_url),
                    &[
                        ("group", group),
                        ("space", &meta),
                        ("repo", group),
                        ("cid", cid),
                    ],
                );
                view["avatar"] = json!(url.expect("the public URL is a URL").as_str());
            }
        }
        Ok(view)
    }
}

/// What each permission set among `scopes`, this host's or another app's
/// in `sets`, is called, and says it is for, once each.
fn labels(scopes: &[&str], sets: &Sets) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for (i, s) in scopes.iter().enumerate() {
        let theirs = || sets.get(*s).map(|set| &set["defs"]["main"]);
        let set = set_of(s).or_else(theirs);
        let set = set.filter(|_| !scopes[..i].contains(s));
        out.extend(
            set.map(|set| json!({"scope": s, "title": set["title"], "text": set["detail"]})),
        );
    }
    out.into()
}

/// Each type of space `scopes` names, as its lexicon declares it, once
/// each.
async fn spaces(host: &Host, scopes: &[&str]) -> Value {
    let kinds: BTreeSet<String> = scopes
        .iter()
        .filter_map(|s| SpaceScope::parse(s))
        .map(|s| s.kind)
        .filter(|k| k != "*")
        .collect();
    let mut out = Vec::new();
    for kind in &kinds {
        out.extend(host.space_declaration(kind).await);
    }
    out.into()
}

/// An app's pending request to sign in as a group, as the caller would
/// approve it: the app, and the groups they may sign it in as, each with
/// what their roles there would let it do.
pub async fn get_authorization(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<get_authorization::Params>,
) -> Result<get_authorization::Output, Error> {
    let uri = p.request_uri.as_str();
    if uri.starts_with(mcp::PREFIX) {
        let view = mcp::mcp_view(&host, uri, &me)?;
        return Ok(typed(view)?);
    }
    let request = pending(&host, uri)?;
    let requested = requested(&request);
    let metadata = host.client(&request.client_id, now_millis()).await;
    let metadata = metadata.map(|c| c.metadata).unwrap_or_default();
    let client = host.app_view(&request.client_id, &metadata);
    let groups = match host.named_group(&request)? {
        Some(named) => vec![named],
        None => host.groups_of(&me)?,
    };
    let sets = host.permission_sets(&requested).await;
    let mut offered = Vec::new();
    for group in &groups {
        offered.push(host.offered(group, &me, &requested, &sets)?);
    }
    // Each set asked for, and any within it a group would give in its
    // place.
    let granted = offered
        .iter()
        .flat_map(|g| g["granted"].as_array().into_iter().flatten());
    let named: Vec<&str> = requested
        .iter()
        .map(String::as_str)
        .chain(granted.filter_map(|g| g["scope"].as_str()))
        .collect();
    let mut out = json!({
        "client": client,
        "requested": objects("scope", &requested),
        "labels": labels(&named, &sets),
        "spaces": spaces(&host, &named).await,
        "groups": offered,
    });
    if let Some(hint) = request.parameters.get("login_hint") {
        out["loginHint"] = hint.clone();
    }
    Ok(typed(out)?)
}

/// Approves an app's pending request to sign in as a group: it gets what
/// the caller's roles there allow, and the grant is theirs.
pub async fn approve_authorization(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<approve_authorization::Input>,
) -> Result<approve_authorization::Output, Error> {
    let (uri, group) = (input.request_uri.as_str(), input.group.as_str());
    if uri.starts_with(mcp::PREFIX) {
        let redirect = mcp::approve(&host, uri, &me, group).await?;
        return Ok(approve_authorization::Output::new(kept(&redirect)?));
    }
    let request = pending(&host, uri)?;
    group_of(&host, group)?;
    host.active(group)?;
    let named = host.named_group(&request)?;
    if named.is_some_and(|n| n != group) {
        return Err(forbidden("the app asked to sign in as another group"));
    }
    // A group has no password: without a role there is nothing to act with.
    let roles = host.roles(group, &me).map_err(internal)?;
    if roles.is_empty() {
        return Err(forbidden("you hold no role in this group"));
    }
    let requested = requested(&request);
    let sets = host.permission_sets(&requested).await;
    let granted = host.narrow(group, &roles, &requested, &sets)?;
    let scope = concrete(&granted, group, &sets);
    let approved = host.approve_request(&request, group, &me, &scope);
    let redirect = approved.map_err(internal)?.ok_or_else(expired)?;
    tracing::info!(
        member = me,
        client = request.client_id,
        group,
        scope,
        "approved"
    );
    Ok(approve_authorization::Output::new(kept(&redirect)?))
}

/// Declines an app's pending request: the browser goes back to it with
/// access_denied.
pub async fn decline_authorization(
    State(host): State<Arc<Host>>,
    Extension(_): Extension<Member>,
    Sent(input): Sent<decline_authorization::Input>,
) -> Result<decline_authorization::Output, Error> {
    let uri = input.request_uri.as_str();
    if uri.starts_with(mcp::PREFIX) {
        let redirect = mcp::decline(&host, uri)?;
        return Ok(decline_authorization::Output::new(kept(&redirect)?));
    }
    let request = pending(&host, uri)?;
    let declined = host.decline_request(&request);
    let redirect = declined.map_err(internal)?.ok_or_else(expired)?;
    Ok(decline_authorization::Output::new(kept(&redirect)?))
}
