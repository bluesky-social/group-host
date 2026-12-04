//! A group's preferences in Bluesky's apps (`app.bsky.actor.getPreferences`
//! and `putPreferences`), kept here as an account's PDS keeps them: an app
//! signed in as the group reads them, and replaces them whole, as far as
//! its token's scope holds calling them at the AppView, and its member
//! still holds `repo:*`. They are Bluesky's AppView's, unless
//! `atproto-proxy` names a service other than `#bsky_appview`: then the
//! call is sent on there, as any other method is (`proxy.rs`).
//!
//! As the reference PDS keeps them for a session without full access,
//! which none acting as a group is: each names its `$type`, in `app.bsky`;
//! a birth date (`personalDetailsPref`) is never set; and an age the PDS
//! would work out from one (`declaredAgePref`) is never kept.

use crate::Host;
use crate::api::invalid;
use crate::oauth_resource::Refusal;
use crate::proxy;
use crate::xrpc::{internal, read_body};
use atproto_server::Error;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use std::sync::Arc;

const GET: &str = "app.bsky.actor.getPreferences";
const PUT: &str = "app.bsky.actor.putPreferences";
/// The AppView a call naming none is for.
const BSKY_APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
/// A birth date, which only a session with full access sets.
const PERSONAL_DETAILS: &str = "app.bsky.actor.defs#personalDetailsPref";
/// An age, which the PDS works out from a birth date.
const DECLARED_AGE: &str = "app.bsky.actor.defs#declaredAgePref";
/// The most bytes a body of preferences may be, as the reference PDS
/// reads a JSON body.
const BODY_AT_MOST: u64 = 150 * 1024;

/// Whether a call is for another AppView's preferences: `atproto-proxy`
/// naming one, or a header no service could be named by.
fn elsewhere(headers: &HeaderMap) -> bool {
    let Some(to) = headers.get("atproto-proxy") else {
        return false;
    };
    let to = to.to_str().unwrap_or_default();
    !matches!(proxy::proxy_target(to), Ok((_, "bsky_appview")))
}

/// The preferences a body lists, to keep: each named by its `$type` in
/// `app.bsky`, and none a session without full access may set, but an
/// age, which is not kept.
fn kept(body: &Value) -> Result<Vec<Value>, Error> {
    let Some(listed) = body["preferences"].as_array() else {
        return Err(invalid("preferences is required"));
    };
    let mut kept = Vec::new();
    for p in listed {
        let Some(name) = p["$type"].as_str() else {
            return Err(invalid("Preference is missing a $type"));
        };
        if !name.starts_with("app.bsky.") {
            return Err(invalid(
                "Some preferences are not in the app.bsky namespace",
            ));
        }
        if name == PERSONAL_DETAILS {
            let said = format!("Do not have authorization to set preferences: {name}");
            return Err(invalid(said));
        }
        if name != DECLARED_AGE {
            kept.push(p.clone());
        }
    }
    Ok(kept)
}

impl Host {
    /// The group a call of `lxm` acts as, once its token may call it at
    /// the AppView it names.
    fn preferring(&self, headers: &HeaderMap, method: &str, lxm: &str) -> Result<String, Refusal> {
        let acting = self.acting(headers, method, &format!("/xrpc/{lxm}"))?;
        let named = headers.get("atproto-proxy").and_then(|v| v.to_str().ok());
        let aud = named.unwrap_or(BSKY_APPVIEW);
        self.may_call(&acting, lxm, aud, proxy::bad_method)?;
        Ok(acting.grant.group)
    }
}

pub async fn get_preferences(
    State(host): State<Arc<Host>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Refusal> {
    if elsewhere(&headers) {
        return proxy::proxy(State(host), Path(GET.into()), method, uri, headers, body).await;
    }
    let group = host.preferring(&headers, "GET", GET)?;
    let preferences = host.store.preferences(&group).map_err(internal)?;
    Ok(Json(json!({ "preferences": preferences })).into_response())
}

pub async fn put_preferences(
    State(host): State<Arc<Host>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, Refusal> {
    if elsewhere(&headers) {
        return proxy::proxy(State(host), Path(PUT.into()), method, uri, headers, body).await;
    }
    let group = host.preferring(&headers, "POST", PUT)?;
    let bytes = read_body(body, BODY_AT_MOST, "PayloadTooLarge").await?;
    let body: Value = serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
    let preferences = kept(&body)?;
    let put = host.store.put_preferences(&group, &preferences);
    put.map_err(internal)?;
    Ok(Json(json!({})).into_response())
}
