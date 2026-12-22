//! Signing in to the console, as oneself, through atproto-server's sign-in
//! kit ([`SignIn`]), whose routes are the console's: `/console/login`,
//! `/console/callback`, `/console/switch` and `/console/logout`.
//!
//! The host is a confidential OAuth client of each person's own PDS, under
//! a client id of its own, its key derived from the host's secret
//! ([`ClientKey`]), through atproto-client's OAuth client
//! ([`login::Client`]): the request pushed, the browser sent to approve
//! it, the code redeemed, and the tokens taken only once the account's own
//! authorization server, followed again from its DID, is the one that
//! issued them. It asks for `atproto` alone: the console's methods act as
//! the group, never as the person, so the host needs only to know who they
//! are. Once their PDS says so, it gives back what it was given unkept,
//! and keeps nothing of theirs ([`Keep::Nothing`]). A request waiting for
//! the browser to come back is kept in the database by its state
//! (atproto-sqlite's `States`), so any of the host's processes answers it.
//! Its client metadata, at its client id, lists its key
//! ([`Clients::jwks_inline`]). A console no deployed authorization server
//! takes a client at (on http, or at a name not public) runs as one for
//! development ([`Site::local_names`]).
//!
//! The browser holds only a cookie the host signed, naming the person
//! ([`Signed`]), HttpOnly and SameSite=Lax; where the console is on https,
//! named `__Host-` first, so the browser keeps it as the console's alone,
//! Secure and for its whole path, and nothing at a name beside it can set
//! one in its place. A request that says it comes from a page elsewhere
//! (an `Origin` other than the console's) is as nobody's, whatever cookie
//! it carries, and signs nobody in or out. A sign-in is answered only in
//! the browser that started it, by a cookie naming the state its request
//! carries, and only at the callback it was begun for, so a link to
//! someone else's approval cannot sign a person in as them. Signing out
//! refuses every cookie of theirs signed before, kept as atproto-sqlite's
//! sign-outs.
//!
//! A browser can be signed in to several accounts at once: signing in to
//! another keeps the one before in a second cookie, of such signed
//! cookies, the one used last first, and switching (`/console/switch`)
//! swaps one of those for the one in use, with no sign-in. Signing out
//! goes on as the one used last, if any is left.
//!
//! The same sign-in signs in to accounts being moved here, for the one
//! moving them, back at the move's own callback (`account_move`).
//!
//! Every server a person's handle leads to (their PDS, its authorization
//! server) is reached only at a public address, as a client's metadata is.

use crate::Host;
use crate::account_move::{self, MOVE_CALLBACK};
use crate::config::Config;
use crate::oauth_dpop::hmac;
use crate::observe;
use crate::secrets::Secrets;
use crate::store::Store;
use anyhow::Context;
use atproto::{Curve, Keypair, jose};
use atproto_client::guard::Guarded;
use atproto_client::identity::Resolver;
use atproto_client::oauth as login;
use atproto_server::Error;
use atproto_server::sign_in::{
    Arrived, Claims, ClientKey, ClientSpec, Clients, Cookie, CookieFormat, Keep, Names, Paths,
    Reason, Setback, SignIn, Site,
};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// The session cookie, as named before `__Host-` (`Host::cookie_name`).
pub const COOKIE: &str = "group_host_session";
/// The cookie naming a sign-in under way.
const STARTED: &str = "group_host_login";
/// The cookie holding the other accounts a browser is signed in to: their
/// session cookies, `~` between, the one used last first.
const OTHERS: &str = "group_host_accounts";
/// How long a sign-in lasts.
const LASTS: Duration = Duration::from_secs(30 * 86_400);
/// The console's key, as its client metadata names it.
const KID: &str = "console";
/// Where a console sign-in comes back to.
const CALLBACK: &str = "/console/callback";
/// Where the console's client metadata is, which makes its client id: at
/// this path exactly, the reference authorization server's consent screen
/// names the client by its hostname alone, not the whole URL.
const CLIENT_METADATA: &str = "/oauth-client-metadata.json";

/// The console's session cookie: its claims (the account, when it was
/// signed and until when, in milliseconds), base64url, then their HMAC by
/// a key derived from the host's secret. It names no login: it holds
/// until it lapses, or its account signs out.
pub struct Signed(Vec<u8>);

impl Signed {
    /// The host's, by its secrets.
    fn of(secrets: &Secrets) -> Signed {
        let key = hmac(
            &secrets.rotation.to_bytes(),
            b"group-host console cookie key",
        );
        Signed(key)
    }
}

impl CookieFormat for Signed {
    fn mint(&self, did: &str, now: i64, until: i64) -> (String, Option<String>) {
        let claims = jose::b64(json!({"did": did, "iat": now, "exp": until}).to_string());
        let sig = jose::b64(hmac(&self.0, claims.as_bytes()));
        (format!("{claims}.{sig}"), None)
    }

    fn read(&self, cookie: &str) -> Option<Claims> {
        let (claims, sig) = cookie.split_once('.')?;
        if jose::b64(hmac(&self.0, claims.as_bytes())) != sig {
            return None;
        }
        // Signed by the host, so its claims are the host's: all there.
        let claims = jose::json_of(claims).unwrap_or_default();
        Some(Claims {
            login: None,
            did: claims["did"].as_str().map(String::from),
            issued_at: claims["iat"].as_i64(),
            expires_at: claims["exp"].as_i64(),
        })
    }
}

/// The key the host signs its client assertions with, as the console.
fn console_key(secrets: &Secrets) -> ClientKey {
    let secret = hmac(
        &secrets.rotation.to_bytes(),
        b"group-host console client key",
    );
    let key = Keypair::from_bytes(Curve::P256, &secret).expect("an HMAC is a P-256 secret");
    ClientKey::new(key, KID).expect("a P-256 key")
}

/// The console's sign-in, and its client's metadata, under its client id
/// and key, each call it makes through [`observe::Calls`]: signing people
/// in, whose sessions it never keeps; and, at the move's callback, signing
/// in to accounts being moved here, whose sessions it keeps in the
/// database while the move is ([`account_move::MOVING`]).
/// Fails for a `CONSOLE_URL` that is no site's, or whose client metadata
/// no authorization server would take.
pub(crate) fn sign_in(
    config: &Config,
    secrets: &Secrets,
    store: &Store,
    guarded: &Guarded,
    identity: &Resolver,
) -> anyhow::Result<(SignIn, Clients)> {
    let site = Site::new(&config.console_url).context("CONSOLE_URL")?;
    let site = site.local_names();
    if site.is_development() {
        tracing::info!(
            console = config.console_url,
            "the console signs people in as a client for development: no deployed authorization server takes one on http, or at a name not public"
        );
    }
    let clients = Clients::new(site.clone(), guarded.clone(), identity.clone());
    let mut clients = clients.key(console_key(secrets)).jwks_inline();
    let scope = format!("atproto {}", account_move::move_scope(config));
    let spec = ClientSpec {
        metadata: CLIENT_METADATA,
        redirects: &[CALLBACK, MOVE_CALLBACK],
        scope: &scope,
        name: Some(config.brand.name.as_deref().unwrap_or("Group host")),
        home: Some("/"),
        confidential: true,
        ..ClientSpec::default()
    };
    let stores = store.stores();
    let oauth = clients
        .client(&spec)?
        .states(stores.states())
        .sessions(stores.sessions().kept_while(account_move::MOVING))
        .sending(Arc::new(observe::Calls));
    let names = Names {
        session: COOKIE.into(),
        accounts: OTHERS.into(),
        state: STARTED.into(),
        host_prefixed: true,
    };
    let paths = Paths {
        login: "/console/login".into(),
        callback: CALLBACK.into(),
        switch: "/console/switch".into(),
        logout: "/console/logout".into(),
        ..Paths::default()
    };
    let (store, given) = (store.clone(), oauth.clone());
    let sign_in = SignIn::new(site, oauth)
        .cookies(names)
        .paths(paths)
        .format(Arc::new(Signed::of(secrets)))
        .logins(stores.logins())
        .lasting(LASTS)
        .scopes(&["atproto"])
        .keep(Keep::Nothing)
        .sign_up_at(&config.signup_pds)
        .saying(Reason::NoInput, "say who you are")
        .on_login(move |arrived| came_back(store.clone(), given.clone(), arrived))
        .failing(answer);
    Ok((sign_in, clients))
}

/// A sign-in come back: a move's, at its callback ([`account_move`]), or
/// a person's, as themselves.
async fn came_back(store: Store, oauth: login::Client, arrived: Arrived) -> Result<Value, Error> {
    if arrived.redirect == MOVE_CALLBACK {
        return account_move::arrived(&store, &oauth, arrived).await;
    }
    tracing::info!(did = arrived.session.did, "signed in to the console");
    Ok(Value::Null)
}

fn failed(status: StatusCode, why: impl Into<String>) -> Response {
    let why = why.into();
    tracing::info!(why, "console sign-in refused");
    (status, format!("Signing in failed: {why}")).into_response()
}

/// Why a sign-in could not start or finish, as the browser is told: by
/// what failed, a failed callback's cause.
fn refused(e: &login::Error) -> Response {
    use login::Error;
    let e = e.cause();
    let (status, why) = match e {
        Error::UnknownState | Error::WrongBrowser | Error::WrongRedirect { .. } => {
            (StatusCode::BAD_REQUEST, TOOK_TOO_LONG.to_string())
        }
        Error::Identity(_) | Error::Handle { .. } => (
            StatusCode::BAD_REQUEST,
            format!("no account we can find: {e}"),
        ),
        Error::Refused(_) | Error::Invalid(_) => (StatusCode::BAD_REQUEST, e.to_string()),
        Error::OAuth(_) | Error::WrongAccount { .. } | Error::Issuer(_) => {
            (StatusCode::FORBIDDEN, e.to_string())
        }
        Error::Store(_) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        _ => (StatusCode::BAD_GATEWAY, e.to_string()),
    };
    failed(status, why)
}

const TOOK_TOO_LONG: &str = "this browser did not start that sign-in, or it took too long";

/// A sign-in that did not happen, as the browser is told: by the OAuth
/// client's failure, else in the kit's status and the words it was given.
fn answer(setback: &Setback) -> Response {
    match &setback.cause {
        Some(e) => refused(e),
        None => failed(setback.status, &setback.message),
    }
}

impl Host {
    /// A cookie's name, as the host sets it: `__Host-` first where the
    /// console is on https.
    pub fn cookie_name(&self, name: &str) -> String {
        Cookie::new(self.console.site(), name)
            .host_prefixed()
            .name()
    }

    /// A session cookie's value, naming `did`, signed `now`.
    pub fn session_cookie(&self, did: &str, now: i64) -> String {
        let until = now + LASTS.as_millis() as i64;
        Signed::of(&self.secrets).mint(did, now, until).0
    }

    /// Who a request's session cookie names, while it lasts and they have
    /// not signed out since it was signed: no one for a request from a page
    /// elsewhere.
    pub async fn console_caller(&self, headers: &HeaderMap) -> Result<Option<String>, Error> {
        let viewer = self.console.who(headers).await?;
        Ok(viewer.map(|v| v.did))
    }
}
