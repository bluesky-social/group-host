//! A group's preferences in Bluesky's apps (`app.bsky.actor.getPreferences`
//! and `putPreferences`), kept here as an account's PDS keeps them: an app
//! signed in as the group reads them, and replaces them whole, as far as
//! its token's scope holds calling them at the AppView, and its member
//! still holds `repo:*`. They are Bluesky's AppView's, unless
//! `atproto-proxy` names a service other than `#bsky_appview`: then the
//! call is sent on there, as any other method is (`proxy.rs`).
//!
//! As the reference PDS keeps them for a session with full access, which
//! every one acting as a group has, its member able to do anything as the
//! group: each names its `$type`, in `app.bsky`; a birth date
//! (`personalDetailsPref`) is kept, and read back with the age the PDS
//! works out from it (`declaredAgePref`), which is never kept itself.
//!
//! Both are typed, but a call for another AppView's is sent on with its
//! body as the lexicon's check read it, and answered as that AppView
//! answered, unchecked (`Reply::through`); the group's own are kept and
//! answered as they were put, each named by its `$type`, read as JSON
//! rather than their generated type, so what is sent on is what came.

use crate::Host;
use crate::api::invalid;
use crate::oauth_resource::Acting;
use crate::proxy;
use crate::schema::app::bsky::actor::get_preferences;
use crate::time::{self, iso, now_millis};
use crate::xrpc::internal;
use atproto::lex::typed;
use atproto_server::Error;
use atproto_server::methods::{Reply, Sent};
use axum::Extension;
use axum::body::Body;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, Uri};
use serde_json::{Value, json};
use std::sync::Arc;

const GET: &str = "app.bsky.actor.getPreferences";
const PUT: &str = "app.bsky.actor.putPreferences";
/// The AppView a call naming none is for.
const BSKY_APPVIEW: &str = "did:web:api.bsky.app#bsky_appview";
/// A birth date, which a session with full access sets.
const PERSONAL_DETAILS: &str = "app.bsky.actor.defs#personalDetailsPref";
/// An age, which the PDS works out from a birth date.
const DECLARED_AGE: &str = "app.bsky.actor.defs#declaredAgePref";
/// The most bytes a body of preferences may be, as the reference PDS
/// reads a JSON body: the method's input limit ([`crate::methods`]).
pub(crate) const BODY_AT_MOST: usize = 150 * 1024;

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
/// `app.bsky`, but an age, which is not kept. The lexicon's check holds
/// that there is a list, that each in it names its `$type`, and that a
/// birth date is a datetime.
fn kept(body: &Value) -> Result<Vec<Value>, Error> {
    let listed = body["preferences"].as_array().into_iter().flatten();
    let mut kept = Vec::new();
    for p in listed {
        let name = p["$type"].as_str().unwrap_or_default();
        if !name.starts_with("app.bsky.") {
            return Err(invalid(
                "Some preferences are not in the app.bsky namespace",
            ));
        }
        if name != DECLARED_AGE {
            kept.push(p.clone());
        }
    }
    Ok(kept)
}

/// How many whole years old one born at `birth` is at `now`, both in
/// milliseconds since 1970, by the calendar in UTC.
fn age(birth: i64, now: i64) -> i64 {
    let (born, today) = (iso(birth), iso(now));
    let year = |at: &str| at[..4].parse::<i64>().unwrap_or_default();
    let before_birthday = today[5..10] < born[5..10];
    year(&today) - year(&born) - i64::from(before_birthday)
}

/// The age the PDS works out from the birth date among `preferences`,
/// if they hold one.
fn declared_age(preferences: &[Value]) -> Option<Value> {
    let details = preferences
        .iter()
        .find(|p| p["$type"] == PERSONAL_DETAILS)?;
    let birth = time::parse(details["birthDate"].as_str()?)?;
    let age = age(birth, now_millis());
    Some(json!({
        "$type": DECLARED_AGE,
        "isOverAge13": age >= 13,
        "isOverAge16": age >= 16,
        "isOverAge18": age >= 18,
    }))
}

/// Who calls for the group's own preferences: their group session, found
/// before the call's lexicon check (`Methods::auth_first_for`), as the
/// reference checks who calls before what they sent. A call for another
/// AppView's finds none here, as `proxy` finds its caller itself.
#[derive(Clone)]
pub struct Preferring(Option<Acting>);

impl FromRequestParts<Arc<Host>> for Preferring {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, host: &Arc<Host>) -> Result<Preferring, Error> {
        if elsewhere(&parts.headers) {
            return Ok(Preferring(None));
        }
        let acting = Acting::from_request_parts(parts, host).await?;
        Ok(Preferring(Some(acting)))
    }
}

impl Host {
    /// The group `acting` acts as, once its token may call `lxm` at the
    /// AppView the call names.
    fn preferring(&self, headers: &HeaderMap, acting: Acting, lxm: &str) -> Result<String, Error> {
        let named = headers.get("atproto-proxy").and_then(|v| v.to_str().ok());
        let aud = named.unwrap_or(BSKY_APPVIEW);
        self.may_call(&acting, lxm, aud, proxy::bad_method)?;
        Ok(acting.grant.group)
    }
}

pub async fn get_preferences(
    State(host): State<Arc<Host>>,
    Extension(Preferring(acting)): Extension<Preferring>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Reply<get_preferences::Output>, Error> {
    let Some(acting) = acting else {
        let proxied = proxy::proxy(
            State(host),
            Path(GET.into()),
            method,
            uri,
            headers,
            Body::empty(),
        );
        return proxied.await.map(Reply::through);
    };
    let group = host.preferring(&headers, acting, GET)?;
    let mut preferences = host.store.preferences(&group).map_err(internal)?;
    preferences.extend(declared_age(&preferences));
    let out: get_preferences::Output = typed(json!({ "preferences": preferences }))?;
    Ok(out.into())
}

pub async fn put_preferences(
    State(host): State<Arc<Host>>,
    Extension(Preferring(acting)): Extension<Preferring>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Sent(body): Sent<Value>,
) -> Result<Reply<()>, Error> {
    let Some(acting) = acting else {
        let sent = Body::from(body.to_string());
        let proxied = proxy::proxy(State(host), Path(PUT.into()), method, uri, headers, sent);
        return proxied.await.map(Reply::through);
    };
    let group = host.preferring(&headers, acting, PUT)?;
    let preferences = kept(&body)?;
    let put = host.store.put_preferences(&group, &preferences);
    put.map_err(internal)?;
    Ok(().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_age_turns_on_the_birthday() {
        let at = |s: &str| time::parse(s).unwrap();
        let born = at("2008-12-22T00:00:00.000Z");
        assert_eq!(age(born, at("2026-12-21T23:59:59.999Z")), 17);
        assert_eq!(age(born, at("2026-12-22T00:00:00.000Z")), 18);
        assert_eq!(age(born, at("2027-01-01T00:00:00.000Z")), 18);
        // Born on the 29th of February, a year older on the 1st of March.
        let leap = at("2008-02-29T12:00:00.000Z");
        assert_eq!(age(leap, at("2026-02-28T23:00:00.000Z")), 17);
        assert_eq!(age(leap, at("2026-03-01T00:00:00.000Z")), 18);
    }
}
