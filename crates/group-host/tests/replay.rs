//! The requests the host's callers send it, each as that caller sends
//! it, and what each reads of the answer: the console (its server, with
//! the browser's cookie), the `atgrp` command, MCP clients, the example
//! apps, and grain (its server as a group's app, and its views through a
//! member's PDS). Each request is written out as it goes on the wire:
//! its query encoded as the caller encodes one, its headers and its body,
//! never through this crate's helpers, which could change with the host.
//! A change to how the host reads a request, or what it answers, that a
//! caller would notice fails here first.
//!
//! An answer is checked for what its caller reads of it, and no more:
//! a field added breaks no caller, and fails nothing here.

mod common;

use atproto::space_auth::sign_request;
use atproto::{Curve, Keypair, dpop, jose};
use common::groups::{INTERNAL, Issuer, NS, auth_for, people, start_group};
use common::members::{keep, membership};
use common::oauth::{App, REDIRECT, WEB_REDIRECT, param};
use common::spaces::{Authority, endpoint, now};
use common::{Running, serve, start, start_reachable};
use group_host::group::{members_space, meta_space};
use group_host::group_invites::inbox_of;
use reqwest::header::HeaderMap;
use serde_json::{Value as Json, json};
use std::sync::{Arc, Mutex};

// The wire.

/// A request's body, as a caller sends it.
enum Body {
    /// None, nor a content type.
    Empty,
    /// JSON, as `application/json`.
    Json(Json),
    /// A form, as `application/x-www-form-urlencoded`.
    Form(Vec<(String, String)>),
    /// Bytes of the type given.
    Raw(Vec<u8>, &'static str),
}

/// What the host answered: its status, headers and body.
struct Heard {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Heard {
    fn json(&self) -> Json {
        serde_json::from_slice(&self.body).unwrap_or(Json::Null)
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|v| v.to_str().unwrap())
    }

    /// Whether the host asked for its DPoP nonce.
    fn wants_nonce(&self) -> bool {
        let challenge = self.header("www-authenticate").unwrap_or_default();
        challenge.contains("use_dpop_nonce") || self.json()["error"] == "use_dpop_nonce"
    }
}

/// A client that follows no redirect, as a server reading where one goes.
fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// Sends `method target` (a path and its query, as written) with
/// `headers` and `body`.
async fn send(
    h: &Running,
    method: &str,
    target: &str,
    headers: &[(&str, String)],
    body: Body,
) -> Heard {
    let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
    let mut req = client().request(method, format!("{}{target}", h.url));
    for (k, v) in headers {
        req = req.header(*k, v);
    }
    req = match body {
        Body::Empty => req,
        Body::Json(v) => req
            .header("content-type", "application/json")
            .body(serde_json::to_vec(&v).unwrap()),
        Body::Form(fields) => req.form(&fields),
        Body::Raw(bytes, mime) => req.header("content-type", mime).body(bytes),
    };
    let res = req.send().await.unwrap();
    Heard {
        status: res.status().as_u16(),
        headers: res.headers().clone(),
        body: res.bytes().await.unwrap().to_vec(),
    }
}

/// A query as Rust's and JavaScript's form encoders write one (atproto's
/// client, `URLSearchParams`): a space as `+`, all but `A-Za-z0-9*-._`
/// escaped, a name given twice sent twice.
fn form(pairs: &[(&str, &str)]) -> String {
    let mut url = reqwest::Url::parse("http://x/").unwrap();
    url.query_pairs_mut().extend_pairs(pairs);
    url.query().unwrap_or_default().to_string()
}

/// `s` as JavaScript's `encodeURIComponent` escapes it.
fn component(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => (b as char).to_string(),
            b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `/xrpc/<nsid>`, with `query` if any.
fn xrpc(nsid: &str, query: &str) -> String {
    match query {
        "" => format!("/xrpc/{nsid}"),
        q => format!("/xrpc/{nsid}?{q}"),
    }
}

/// Whether `got` shows `want`: an object every field `want` names,
/// as `want` has it, and any others; an array each of `want`'s items, in
/// order, and no more; anything else equal. A string in angle brackets
/// is any value of that kind (`<string>`, `<number>`, `<bool>`,
/// `<array>`, `<object>`, `<some>` for anything but null), `<none>` a
/// field absent or null; `{"<every>": x}` an array, each item showing x.
/// Each place it does not, with the path to it.
fn misses(path: &str, got: &Json, want: &Json, out: &mut Vec<String>) {
    match want {
        Json::String(s) if s.starts_with('<') && s.ends_with('>') => {
            let shows = match s.as_str() {
                "<string>" => got.is_string(),
                "<number>" => got.is_number(),
                "<bool>" => got.is_boolean(),
                "<array>" => got.is_array(),
                "<object>" => got.is_object(),
                "<some>" => !got.is_null(),
                "<none>" => got.is_null(),
                other => panic!("no kind {other}"),
            };
            if !shows {
                out.push(format!("{path}: {got} is not {s}"));
            }
        }
        Json::Object(fields) if fields.contains_key("<every>") => match got.as_array() {
            Some(items) => {
                for (i, item) in items.iter().enumerate() {
                    misses(&format!("{path}[{i}]"), item, &fields["<every>"], out);
                }
            }
            None => out.push(format!("{path}: {got} is no array")),
        },
        Json::Object(fields) => {
            for (k, w) in fields {
                misses(&format!("{path}.{k}"), &got[k], w, out);
            }
        }
        Json::Array(items) => match got.as_array() {
            Some(got) if got.len() == items.len() => {
                for (i, (g, w)) in got.iter().zip(items).enumerate() {
                    misses(&format!("{path}[{i}]"), g, w, out);
                }
            }
            _ => out.push(format!("{path}: {got} is not {want}")),
        },
        _ if got != want => out.push(format!("{path}: {got}, not {want}")),
        _ => {}
    }
}

/// That `heard` is `status` and its body shows `want`, as [`misses`]
/// reads it; `what` names the request in what fails.
#[track_caller]
fn expect(what: &str, heard: &Heard, status: u16, want: Json) {
    let got = heard.json();
    let mut out = Vec::new();
    if heard.status != status {
        out.push(format!("status {}, not {status}", heard.status));
    }
    misses("", &got, &want, &mut out);
    assert!(
        out.is_empty(),
        "{what}:\n  {}\nanswered {got}",
        out.join("\n  ")
    );
}

/// That `heard` refused with `status` and the error `name`.
#[track_caller]
fn refused(what: &str, heard: &Heard, status: u16, name: &str) {
    expect(what, heard, status, json!({"error": name}));
}

// How each caller says who it is.

/// The console's session cookie for `who`, as the browser holds it and
/// the console's server forwards it.
fn cookie(h: &Running, who: &Authority) -> (&'static str, String) {
    let name = h.host.cookie_name(group_host::console_login::COOKIE);
    let value = h
        .host
        .session_cookie(&who.did, group_host::time::now_millis());
    ("cookie", format!("{name}={value}"))
}

/// What the console's server sends with each request it forwards for
/// `who`: their cookie, and where the page was asked; never an `Origin`.
fn console(h: &Running, who: &Authority) -> Vec<(&'static str, String)> {
    vec![
        cookie(h, who),
        ("x-forwarded-host", "host.test".into()),
        ("x-forwarded-proto", "https".into()),
        ("x-forwarded-for", "127.0.0.1".into()),
    ]
}

/// Service auth from `who` for this host, for `lxm`, as their PDS makes
/// one for atgrp (`getServiceAuth?aud=<host>&lxm=`).
fn bearer(h: &Running, who: &Authority, lxm: &str) -> (&'static str, String) {
    auth_for(who, &h.host.config.service_did, lxm)
}

/// Service auth from `who` for the host's `#atgrp` service, as a PDS
/// makes one when it proxies a call (`atproto-proxy: <host>#atgrp`).
fn proxied(h: &Running, who: &Authority, lxm: &str) -> (&'static str, String) {
    auth_for(who, &format!("{}#atgrp", h.host.config.service_did), lxm)
}

/// A DPoP proof from `app` of `method` to `target`, its query left out
/// of `htu` as every caller does, hashing `token` if given.
fn proof(h: &Running, app: &App, method: &str, target: &str, token: Option<&str>) -> String {
    let path = target.split('?').next().unwrap();
    app.proof_with(h, method, path, |c: &mut dpop::Claims| {
        c.ath = token.map(jose::sha256);
    })
}

/// `method target` with a fresh proof from `app` and `headers`, sent
/// once more with the host's nonce if it asks, as every caller does.
async fn proved(
    h: &Running,
    app: &App,
    method: &str,
    target: &str,
    headers: &[(&str, String)],
    body: impl Fn() -> Body,
) -> Heard {
    let token = headers
        .iter()
        .find(|(k, _)| *k == "authorization")
        .and_then(|(_, v)| v.strip_prefix("DPoP "));
    let mut heard = None;
    for _ in 0..2 {
        let mut all = headers.to_vec();
        all.push(("dpop", proof(h, app, method, target, token)));
        let said = send(h, method, target, &all, body()).await;
        if let Some(nonce) = said.header("dpop-nonce") {
            *app.nonce.lock().unwrap() = Some(nonce.to_string());
        }
        let again = said.wants_nonce();
        heard = Some(said);
        if !again {
            break;
        }
    }
    heard.unwrap()
}

/// `method target` as `group`, with the DPoP token `token` bound to
/// `app`'s key.
async fn as_group(
    h: &Running,
    app: &App,
    token: &str,
    method: &str,
    target: &str,
    body: impl Fn() -> Body,
) -> Heard {
    let headers = [("authorization", format!("DPoP {token}"))];
    proved(h, app, method, target, &headers, body).await
}

/// The four headers a syncer reads `repo` with: its credential, signed
/// by `key`.
fn credentialed(credential: &str, key: &Keypair, repo: &str) -> Vec<(&'static str, String)> {
    let authorization = format!("Atproto-Space-Credential {credential}");
    sign_request(key, &authorization, repo)
        .unwrap()
        .into_iter()
        .collect()
}

// A group to replay against.

/// Riders: started by Alice, Bob a member, Carol neither.
struct Riders {
    did: String,
    alice: Authority,
    bob: Authority,
    carol: Authority,
}

impl Riders {
    fn meta(&self) -> String {
        meta_space(&self.did)
    }

    fn members(&self) -> String {
        members_space(&self.did)
    }
}

async fn riders(h: &Running, policy: &str) -> Riders {
    let [alice, bob, carol] = people(h).await;
    let body =
        json!({"handle": "riders.groups.test", "displayName": "Riders", "joinPolicy": policy});
    let did = start_group(h, &alice, body).await;
    keep(h, &did, "membership", &bob.did, membership(&["member"])).await;
    Riders {
        did,
        alice,
        bob,
        carol,
    }
}

/// A group token from the console's server for `who`, for `space`:
/// `getGroupAuth` with their cookie and a proof, and no `authorization`.
async fn console_token(
    h: &Running,
    app: &App,
    who: &Authority,
    group: &str,
    space: &str,
) -> String {
    let target = xrpc(&format!("{INTERNAL}.getGroupAuth"), "");
    let body = || Body::Json(json!({"group": group, "space": space}));
    let heard = proved(h, app, "POST", &target, &console(h, who), body).await;
    expect(
        "getGroupAuth from the console",
        &heard,
        200,
        json!({"accessJwt": "<string>"}),
    );
    heard.json()["accessJwt"].as_str().unwrap().to_string()
}

/// A group token from atgrp for `who`, for `space`: `getGroupAuth` with
/// their service auth and a proof.
async fn atgrp_token(h: &Running, app: &App, who: &Authority, group: &str, space: &str) -> String {
    let lxm = format!("{INTERNAL}.getGroupAuth");
    let headers = [bearer(h, who, &lxm)];
    let body = || Body::Json(json!({"group": group, "space": space}));
    let heard = proved(h, app, "POST", &xrpc(&lxm, ""), &headers, body).await;
    expect(
        "getGroupAuth from atgrp",
        &heard,
        200,
        json!({"accessJwt": "<string>"}),
    );
    heard.json()["accessJwt"].as_str().unwrap().to_string()
}

/// A PNG of one pixel.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

// The console (web/): its server's loads and actions (`#lib/data.ts`'s
// `xrpc`, `call` and `act`, `#lib/asGroup.ts`), forwarded with the
// browser's cookie by `hooks.server.ts`; and what the browser asks of the
// host through the console's proxy.

#[tokio::test]
async fn the_console() {
    let h = &start(&[], false).await;
    let r = riders(h, "approval").await;
    let (g, alice, bob, carol) = (r.did.as_str(), &r.alice, &r.bob, &r.carol);
    let get = |who: &Authority, nsid: &str, query: &str| {
        let target = xrpc(&format!("{INTERNAL}.{nsid}"), query);
        let headers = console(h, who);
        async move { send(h, "GET", &target, &headers, Body::Empty).await }
    };
    // `act`: JSON only when there is input, else no body and no type.
    let act = |who: &Authority, nsid: &str, input: Option<Json>| {
        let target = xrpc(nsid, "");
        let headers = console(h, who);
        let body = input.map_or(Body::Empty, Body::Json);
        async move { send(h, "POST", &target, &headers, body).await }
    };
    let int = |name: &str| format!("{INTERNAL}.{name}");

    // The layout: the brand (its query with no `?`), the viewer, and
    // their invites; the home page their groups.
    let heard = get(alice, "getBrand", "").await;
    expect("getBrand", &heard, 200, json!("<object>"));
    let heard = get(alice, "getViewer", "").await;
    let viewer =
        json!({"actor": {"did": alice.did, "canCreateGroup": "<bool>"}, "signUpAt": "<string>"});
    expect("getViewer", &heard, 200, viewer);
    expect(
        "getActorInvites",
        &get(alice, "getActorInvites", "").await,
        200,
        json!({"invites": []}),
    );
    let q = form(&[("actor", &alice.did)]);
    let heard = get(alice, "getActorGroups", &q).await;
    expect(
        "getActorGroups",
        &heard,
        200,
        json!({"groups": [{"did": g, "handle": "riders.groups.test"}]}),
    );

    // A group's page: its handle resolved, then its view, members,
    // invites and connected apps.
    let q = form(&[("handle", "riders.groups.test")]);
    let heard = send(
        h,
        "GET",
        &xrpc("com.atproto.identity.resolveHandle", &q),
        &console(h, alice),
        Body::Empty,
    )
    .await;
    expect("resolveHandle", &heard, 200, json!({"did": g}));
    let q = form(&[("group", g)]);
    let heard = get(alice, "getGroup", &q).await;
    let view = json!({
        "group": {
            "did": g,
            "handle": "riders.groups.test",
            "displayName": "Riders",
            "joinPolicy": "approval",
            "memberCount": 2,
            "meta": "<some>",
            "viewer": {"member": "<some>", "actions": "<array>", "roles": {"<every>": {"role": "<string>"}}},
        },
        "roles": {"<every>": {"key": "<string>"}},
        "bindings": "<array>",
        "spaces": {"<every>": {"uri": "<string>"}},
    });
    expect("getGroup", &heard, 200, view);
    let members = form(&[("group", g), ("limit", "5")]);
    let heard = get(alice, "listMembers", &members).await;
    let listed = json!({"members": {"<every>": {"actor": {"did": "<string>"}, "roles": {"<every>": {"role": "<string>"}}}}});
    expect("listMembers", &heard, 200, listed);
    let searched = form(&[("group", g), ("limit", "5"), ("q", "x")]);
    expect(
        "listMembers by name",
        &get(alice, "listMembers", &searched).await,
        200,
        json!({"members": "<array>"}),
    );
    expect(
        "listInvites",
        &get(alice, "listInvites", &q).await,
        200,
        json!({"invites": []}),
    );
    expect(
        "listConnectedApps",
        &get(alice, "listConnectedApps", &q).await,
        200,
        json!({"apps": []}),
    );
    // Settings: app passwords, group tokens, recovery keys.
    expect(
        "listAppPasswords",
        &get(alice, "listAppPasswords", &q).await,
        200,
        json!({"passwords": []}),
    );
    expect(
        "listGroupTokens",
        &get(alice, "listGroupTokens", &q).await,
        200,
        json!("<object>"),
    );
    expect(
        "listRecoveryKeys",
        &get(alice, "listRecoveryKeys", &q).await,
        200,
        json!("<object>"),
    );
    // The new group form asks whether an address is free, the address
    // escaped as `encodeURIComponent` does; the handle box searches.
    let q = format!("address={}", component("bikers.groups.test"));
    expect(
        "checkAddress",
        &get(alice, "checkAddress", &q).await,
        200,
        json!({"available": true}),
    );
    let q = format!("q={}&limit=6", component("ali"));
    expect(
        "searchActors",
        &get(alice, "searchActors", &q).await,
        200,
        json!({"actors": "<array>"}),
    );
    let heard = send(
        h,
        "GET",
        &xrpc("com.atproto.server.describeServer", ""),
        &console(h, alice),
        Body::Empty,
    )
    .await;
    expect(
        "describeServer",
        &heard,
        200,
        json!({"availableUserDomains": [".groups.test"]}),
    );

    // Writes as the group: a token for the space, the write, the token
    // revoked; each carrying the group as `repo`.
    let app = App::new("console");
    let (meta, members) = (r.meta(), r.members());
    let token = console_token(h, &app, alice, g, &members).await;
    let write = |nsid: &str, body: Json| {
        let (app, token, target) = (&app, token.clone(), xrpc(nsid, ""));
        async move { as_group(h, app, &token, "POST", &target, || Body::Json(body.clone())).await }
    };
    let rule = json!({"repo": g, "space": members, "collection": format!("{NS}.rule"),
        "record": {"$type": format!("{NS}.rule"), "title": "Ride safe", "text": "Helmets on."}});
    let heard = write("com.atproto.space.createRecord", rule).await;
    expect(
        "createRecord a rule",
        &heard,
        200,
        json!({"uri": "<string>", "cid": "<string>"}),
    );
    let rule_rkey = heard.json()["uri"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_string();
    let roles = json!({"repo": g, "space": members, "writes": [{
        "$type": "com.atproto.space.applyWrites#create", "collection": format!("{NS}.role"), "rkey": "riders",
        "value": {"$type": format!("{NS}.role"), "displayName": "Riders", "default": false,
            "permissions": ["include:org.atgrp.authModerate"], "canAssign": []},
    }]});
    expect(
        "applyWrites a role",
        &write("com.atproto.space.applyWrites", roles).await,
        200,
        json!("<object>"),
    );
    // Admitting Carol, who asked.
    act(carol, "org.atgrp.requestJoin", Some(json!({"group": g}))).await;
    let admit = json!({"repo": g, "space": members, "collection": format!("{NS}.membership"), "rkey": carol.did,
        "record": {"$type": format!("{NS}.membership"), "roles": ["member"], "createdAt": "2026-11-30T00:00:00.000Z"}});
    expect(
        "createRecord a membership",
        &write("com.atproto.space.createRecord", admit).await,
        200,
        json!({"uri": "<string>"}),
    );
    let roles = json!({"repo": g, "space": members, "collection": format!("{NS}.membership"), "rkey": carol.did,
        "record": {"$type": format!("{NS}.membership"), "roles": ["member", "riders"], "createdAt": "2026-11-30T00:00:00.000Z"}});
    expect(
        "putRecord a membership",
        &write("com.atproto.space.putRecord", roles).await,
        200,
        json!({"uri": "<string>"}),
    );
    let label = json!({"repo": g, "space": members, "collection": "com.atproto.label.record",
        "record": {"$type": "com.atproto.label.record", "uri": carol.did, "val": "spam", "cts": "2026-11-30T00:00:00.000Z"}});
    expect(
        "createRecord a label on an account",
        &write("com.atproto.space.createRecord", label).await,
        200,
        json!({"uri": "<string>"}),
    );
    let eject = json!({"repo": g, "space": members, "collection": format!("{NS}.membership"), "rkey": carol.did});
    expect(
        "deleteRecord a membership",
        &write("com.atproto.space.deleteRecord", eject).await,
        200,
        json!("<object>"),
    );
    let unrule =
        json!({"repo": g, "space": members, "collection": format!("{NS}.rule"), "rkey": rule_rkey});
    expect(
        "deleteRecord a rule",
        &write("com.atproto.space.deleteRecord", unrule).await,
        200,
        json!("<object>"),
    );
    let heard = send(
        h,
        "POST",
        "/oauth/revoke",
        &[],
        Body::Form(vec![("token".into(), token.clone())]),
    )
    .await;
    assert_eq!(heard.status, 200, "revoke");

    // The profile: a picture uploaded, then the about record put whole;
    // the picture read back through `/img`, as the page shows it.
    let token = console_token(h, &app, alice, g, &meta).await;
    let heard = as_group(
        h,
        &app,
        &token,
        "POST",
        "/xrpc/com.atproto.repo.uploadBlob",
        || Body::Raw(PNG.to_vec(), "image/png"),
    )
    .await;
    let uploaded = json!({"blob": {"$type": "blob", "ref": {"$link": "<string>"}, "mimeType": "image/png", "size": PNG.len()}});
    expect("uploadBlob", &heard, 200, uploaded);
    let blob = heard.json()["blob"].clone();
    let about = json!({"repo": g, "space": meta, "collection": format!("{NS}.about"), "rkey": "self",
        "record": {"$type": format!("{NS}.about"), "displayName": "Riders", "description": "We ride.", "avatar": blob}});
    let write = |nsid: &str, body: Json| {
        let (app, token, target) = (&app, token.clone(), xrpc(nsid, ""));
        async move { as_group(h, app, &token, "POST", &target, || Body::Json(body.clone())).await }
    };
    expect(
        "putRecord the about",
        &write("com.atproto.space.putRecord", about).await,
        200,
        json!({"uri": "<string>"}),
    );
    let config = json!({"repo": g, "space": meta, "collection": format!("{NS}.config"), "rkey": "self",
        "record": {"$type": format!("{NS}.config"), "joinPolicy": "open"}});
    expect(
        "putRecord the config",
        &write("com.atproto.space.putRecord", config).await,
        200,
        json!({"uri": "<string>"}),
    );
    let config = json!({"repo": g, "space": meta, "collection": format!("{NS}.config"), "rkey": "self",
        "record": {"$type": format!("{NS}.config"), "joinPolicy": "approval"}});
    write("com.atproto.space.putRecord", config).await;
    // Who may read meta: the policy as it was, the `repo` beside it.
    let policy = json!({"repo": g, "space": meta, "policy": {"grants": [{"role": "member", "read": true}, {"role": "admin", "read": true}],
        "$type": format!("{NS}.policy"), "publicRead": true}});
    expect(
        "updateSpace",
        &write("com.atproto.space.updateSpace", policy).await,
        200,
        json!("<none>"),
    );
    let cid = blob["ref"]["$link"].as_str().unwrap();
    let heard = send(
        h,
        "GET",
        &format!("/img/{g}/{cid}"),
        &console(h, alice),
        Body::Empty,
    )
    .await;
    assert_eq!(
        (heard.status, heard.header("content-type")),
        (200, Some("image/png"))
    );
    assert_eq!(heard.body, PNG);

    // An invite in Carol's inbox, and taken back by its URI.
    let inbox = inbox_of(&carol.did);
    let token = console_token(h, &app, alice, g, &inbox).await;
    let invite = json!({"repo": g, "space": inbox, "collection": format!("{NS}.invite"),
        "record": {"$type": format!("{NS}.invite"), "message": "Ride with us", "createdAt": "2026-11-30T00:00:00.000Z"}});
    let heard = as_group(
        h,
        &app,
        &token,
        "POST",
        "/xrpc/com.atproto.space.createRecord",
        || Body::Json(invite.clone()),
    )
    .await;
    expect(
        "createRecord an invite",
        &heard,
        200,
        json!({"uri": "<string>"}),
    );
    let uri = heard.json()["uri"].as_str().unwrap().to_string();
    let q = form(&[("group", g)]);
    let heard = get(alice, "listInvites", &q).await;
    expect(
        "listInvites",
        &heard,
        200,
        json!({"invites": [{"invitee": carol.did, "uri": uri}]}),
    );
    let heard = get(carol, "getActorInvites", "").await;
    expect(
        "getActorInvites",
        &heard,
        200,
        json!({"invites": [{"group": {"did": g}}]}),
    );
    let (space, rest) = uri.split_once(&format!("/{g}/")).unwrap();
    let rkey = rest.rsplit('/').next().unwrap();
    let undo =
        json!({"repo": g, "space": space, "collection": format!("{NS}.invite"), "rkey": rkey});
    let heard = as_group(
        h,
        &app,
        &token,
        "POST",
        "/xrpc/com.atproto.space.deleteRecord",
        || Body::Json(undo.clone()),
    )
    .await;
    expect("deleteRecord an invite", &heard, 200, json!("<object>"));

    // Joining: Carol asks, takes it back, asks again; Alice turns her
    // down.
    let join = json!({"group": g, "message": "Me too"});
    let heard = act(carol, "org.atgrp.requestJoin", Some(join)).await;
    expect("requestJoin", &heard, 200, json!({"status": "pending"}));
    expect(
        "cancelJoinRequest",
        &act(
            carol,
            "org.atgrp.cancelJoinRequest",
            Some(json!({"group": g})),
        )
        .await,
        200,
        json!("<none>"),
    );
    act(carol, "org.atgrp.requestJoin", Some(json!({"group": g}))).await;
    let deny = json!({"group": g, "member": carol.did});
    expect(
        "denyJoinRequest",
        &act(alice, "org.atgrp.denyJoinRequest", Some(deny)).await,
        200,
        json!("<none>"),
    );
    // Invited again, Carol turns it down.
    as_group(
        h,
        &app,
        &token,
        "POST",
        "/xrpc/com.atproto.space.createRecord",
        || Body::Json(invite.clone()),
    )
    .await;
    let heard = act(carol, &int("declineInvite"), Some(json!({"group": g}))).await;
    expect("declineInvite", &heard, 200, json!("<object>"));

    // Moderation: Bob reports Alice; Alice reads the queue (the escalated
    // tab's `tags` repeated), the history, and acts.
    let report = json!({"group": g, "subject": alice.did, "reasonType": "org.atgrp.mod.defs#reasonSpam", "reason": "Ads"});
    expect(
        "submitReport",
        &act(bob, "org.atgrp.mod.submitReport", Some(report)).await,
        200,
        json!({"eventId": "<string>"}),
    );
    let target = xrpc(
        "org.atgrp.mod.querySubjects",
        &form(&[("group", g), ("status", "open")]),
    );
    let heard = send(h, "GET", &target, &console(h, alice), Body::Empty).await;
    // Carol is in it too, by the label on her.
    let queue = json!({"subjects": [
        {"subject": carol.did, "status": "open", "reportCount": 0, "tags": [], "actor": {"did": carol.did}},
        {"subject": alice.did, "status": "open", "reportCount": 1, "tags": [], "actor": {"did": alice.did}},
    ]});
    expect("querySubjects", &heard, 200, queue);
    let target = xrpc(
        "org.atgrp.mod.querySubjects",
        &form(&[("group", g), ("status", "open"), ("tags", "escalated")]),
    );
    let heard = send(h, "GET", &target, &console(h, alice), Body::Empty).await;
    expect(
        "querySubjects escalated",
        &heard,
        200,
        json!({"subjects": []}),
    );
    let target = xrpc(
        "org.atgrp.mod.querySubjectHistory",
        &form(&[("group", g), ("subject", &alice.did), ("sort", "oldest")]),
    );
    let heard = send(h, "GET", &target, &console(h, alice), Body::Empty).await;
    expect(
        "querySubjectHistory",
        &heard,
        200,
        json!({"events": {"<every>": "<object>"}}),
    );
    let update = json!({"group": g, "subject": alice.did, "status": "resolved", "addTags": ["escalated"], "note": "Handled"});
    expect(
        "updateSubject",
        &act(alice, "org.atgrp.mod.updateSubject", Some(update)).await,
        200,
        json!("<object>"),
    );
    let q = form(&[
        ("group", g),
        ("space", &members),
        ("collection", "com.atproto.label.record"),
        ("field", "uri"),
        ("equals", &carol.did),
        ("limit", "100"),
    ]);
    let heard = get(alice, "listSpaceRecords", &q).await;
    let labels = json!({"records": [{"repo": g, "uri": "<string>", "value": {"val": "spam"}}]});
    expect("listSpaceRecords labels", &heard, 200, labels);
    // An account the host has not seen is `ActorNotFound`, which the
    // console reads by its name, whatever its status.
    let q = form(&[("actor", &carol.did)]);
    refused(
        "getActor",
        &get(alice, "getActor", &q).await,
        400,
        "ActorNotFound",
    );

    // Labels the group defines.
    let define = json!({"group": g, "label": "off-topic", "name": "Off topic", "lang": "en", "description": "Not about riding.",
        "severity": "inform", "blurs": "none", "defaultSetting": "warn"});
    expect(
        "putLabelDefinition",
        &act(alice, &int("putLabelDefinition"), Some(define)).await,
        200,
        json!("<object>"),
    );
    let undefine = json!({"group": g, "label": "off-topic"});
    expect(
        "deleteLabelDefinition",
        &act(alice, &int("deleteLabelDefinition"), Some(undefine)).await,
        200,
        json!("<object>"),
    );

    // App passwords: made (`call`, reading the password), and revoked.
    let made = json!({"group": g, "name": "bot", "privileged": false});
    let heard = act(alice, &int("createAppPassword"), Some(made)).await;
    expect(
        "createAppPassword",
        &heard,
        200,
        json!({"name": "bot", "password": "<string>"}),
    );
    let gone = json!({"group": g, "name": "bot"});
    expect(
        "revokeAppPassword",
        &act(alice, &int("revokeAppPassword"), Some(gone)).await,
        200,
        json!("<object>"),
    );

    // Switched off and on.
    expect(
        "deactivateGroup",
        &act(alice, &int("deactivateGroup"), Some(json!({"group": g}))).await,
        200,
        json!("<object>"),
    );
    expect(
        "activateGroup",
        &act(alice, &int("activateGroup"), Some(json!({"group": g}))).await,
        200,
        json!("<object>"),
    );

    // Moving an account here, with none signed in to move: a start with
    // no address sends `{}`, a cancel no body at all, each read as far as
    // that.
    let heard = get(carol, "getAccountMove", "").await;
    expect("getAccountMove", &heard, 200, json!("<object>"));
    let heard = act(carol, &int("startAccountMove"), Some(json!({}))).await;
    refused("startAccountMove", &heard, 400, "NotFound");
    let heard = act(carol, &int("cancelAccountMove"), None).await;
    refused("cancelAccountMove", &heard, 400, "NotFound");

    // A new group from the form, and deleted from its settings.
    let made = json!({"handle": "bikers.groups.test", "displayName": "Bikers", "description": "Two wheels.", "joinPolicy": "open"});
    let heard = act(bob, &int("createGroup"), Some(made)).await;
    expect("createGroup", &heard, 200, json!({"did": "<string>"}));
    let bikers = heard.json()["did"].as_str().unwrap().to_string();
    let heard = act(bob, &int("deleteGroup"), Some(json!({"group": bikers}))).await;
    expect("deleteGroup", &heard, 200, json!("<object>"));

    // On a host that starts groups by invite, a code redeemed from the
    // form on /new or /move (`redeem`), trimmed by the console; read as
    // far as `ok`, a refusal by its name.
    let grain = Issuer::serve().await;
    let (op, closed) = operated(&grain.vars()).await;
    let closed = &closed;
    let [dana, erin, fay] = people(closed).await;
    let code = "host-test-aaaaa-bbbbb";
    let now = group_host::time::now_millis();
    let made = closed.host.store.create_invite_code(code, 1, &op.did, now);
    made.unwrap();
    let redeem = |who: &Authority| {
        let target = xrpc(&int("redeemInviteCode"), "");
        let headers = console(closed, who);
        let body = Body::Json(json!({"code": code}));
        async move { send(closed, "POST", &target, &headers, body).await }
    };
    expect(
        "redeemInviteCode",
        &redeem(&dana).await,
        200,
        json!("<object>"),
    );
    let heard = redeem(&erin).await;
    refused("redeemInviteCode", &heard, 400, "InvalidInviteCode");

    // An app's admission in the address of /new or /move (`?admit=`),
    // spent by the page's load (`admitting`): read for `issuer`, a refusal
    // by its name.
    let admit = |who: &Authority, token: String| {
        let target = xrpc(&int("redeemAdmission"), "");
        let headers = console(closed, who);
        let body = Body::Json(json!({"token": token}));
        async move { send(closed, "POST", &target, &headers, body).await }
    };
    let heard = admit(&erin, grain.admits(closed, &erin.did)).await;
    let taken = json!({"issuer": common::groups::GRAIN});
    expect("redeemAdmission", &heard, 200, taken);
    let heard = admit(&fay, grain.admits(closed, &dana.did)).await;
    refused("redeemAdmission", &heard, 400, "AdmissionForAnother");
    let heard = admit(&fay, "not a token".into()).await;
    refused("redeemAdmission", &heard, 400, "InvalidAdmission");

    // Signing out, a form from the browser, which sends its `Origin`.
    let mut headers = vec![cookie(h, alice), ("origin", "https://host.test".into())];
    headers.push(("content-type", "application/x-www-form-urlencoded".into()));
    let heard = send(h, "POST", "/console/logout", &headers, Body::Empty).await;
    assert_eq!(heard.status, 303, "logout");
}

// The atgrp command (crates/atgrp): service auth from the person's PDS
// for each call, its query encoded by atproto's client; and writes as
// the group through a DPoP session of its own.

/// A host whose operator is Alice, signed in at a directory it reads,
/// starting groups by invite, and set with `vars` too: Alice, and the
/// host.
async fn operated(vars: &[(&str, &str)]) -> (Authority, Running) {
    let directory = start(&[], false).await;
    let [alice, ..] = people(&directory).await;
    let plc = directory.host.config.plc_url.clone();
    let mut all = vec![
        ("PLC_URL", plc.as_str()),
        ("HOST_ADMINS", alice.did.as_str()),
        ("INVITE_REQUIRED", "true"),
    ];
    all.extend_from_slice(vars);
    let h = start(&all, false).await;
    (alice, h)
}

#[tokio::test]
async fn the_atgrp_command() {
    let h = &start(&[], false).await;
    let [alice, bob, carol] = people(h).await;
    let get = |who: &Authority, nsid: &str, query: &str| {
        let target = xrpc(nsid, query);
        let headers = [bearer(h, who, nsid)];
        async move { send(h, "GET", &target, &headers, Body::Empty).await }
    };
    let call = |who: &Authority, nsid: &str, input: Json| {
        let target = xrpc(nsid, "");
        let headers = [bearer(h, who, nsid)];
        async move { send(h, "POST", &target, &headers, Body::Json(input)).await }
    };
    let int = |name: &str| format!("{INTERNAL}.{name}");

    // `group create`, then the handle resolved as every command does.
    let made = json!({"handle": "riders.groups.test", "displayName": "riders", "description": "We ride.", "joinPolicy": "approval"});
    let heard = call(&alice, &int("createGroup"), made).await;
    expect(
        "createGroup",
        &heard,
        200,
        json!({"did": "<string>", "meta": "<string>", "members": "<string>"}),
    );
    let g = heard.json()["did"].as_str().unwrap().to_string();
    let g = g.as_str();
    let (meta, members) = (meta_space(g), members_space(g));
    let q = form(&[("handle", "riders.groups.test")]);
    expect(
        "resolveHandle",
        &get(&alice, "com.atproto.identity.resolveHandle", &q).await,
        200,
        json!({"did": g}),
    );
    keep(h, g, "membership", &bob.did, membership(&["member"])).await;

    // `group show`.
    let q = form(&[("group", g)]);
    let shown = json!({
        "group": {"handle": "riders.groups.test", "did": g, "displayName": "riders", "joinPolicy": "approval", "memberCount": 2},
        "roles": {"<every>": {"key": "<string>", "name": "<string>"}},
        "spaces": {"<every>": {"uri": "<string>"}},
    });
    expect(
        "getGroup",
        &get(&alice, &int("getGroup"), &q).await,
        200,
        shown,
    );
    let q = form(&[("group", g), ("limit", "100")]);
    let listed = json!({"members": {"<every>": {"actor": {"handle": "<some>", "did": "<string>"}, "roles": {"<every>": {"role": "<string>"}}}}});
    expect(
        "listMembers",
        &get(&alice, &int("listMembers"), &q).await,
        200,
        listed,
    );

    // Writes as the group: the resource's metadata, a token, the write.
    let heard = send(
        h,
        "GET",
        "/.well-known/oauth-protected-resource",
        &[],
        Body::Empty,
    )
    .await;
    expect(
        "oauth-protected-resource",
        &heard,
        200,
        json!({"resource": "https://host.test"}),
    );
    let write = |space: &str, nsid: &str, body: Json| {
        let (space, target) = (space.to_string(), xrpc(nsid, ""));
        let (alice, h) = (&alice, &h);
        async move {
            let app = App::new("atgrp");
            let token = atgrp_token(h, &app, alice, g, &space).await;
            as_group(h, &app, &token, "POST", &target, || {
                Body::Json(body.clone())
            })
            .await
        }
    };
    // `rule set` with no key, and with the key of one listed; `rule
    // delete`.
    let rule = json!({"repo": g, "space": members, "collection": format!("{NS}.rule"),
        "record": {"$type": format!("{NS}.rule"), "title": "Ride safe", "text": "Helmets on.", "order": 1}});
    let heard = write(&members, "com.atproto.space.createRecord", rule).await;
    expect(
        "createRecord a rule",
        &heard,
        200,
        json!({"uri": "<string>"}),
    );
    let rkey = heard.json()["uri"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_string();
    let rule = json!({"repo": g, "space": members, "collection": format!("{NS}.rule"), "rkey": rkey,
        "record": {"$type": format!("{NS}.rule"), "title": "Ride safe", "text": "Lights at night."}});
    expect(
        "putRecord a rule",
        &write(&members, "com.atproto.space.putRecord", rule).await,
        200,
        json!({"uri": "<string>"}),
    );
    let unrule =
        json!({"repo": g, "space": members, "collection": format!("{NS}.rule"), "rkey": rkey});
    expect(
        "deleteRecord a rule",
        &write(&members, "com.atproto.space.deleteRecord", unrule).await,
        200,
        json!("<object>"),
    );
    // `group seed`'s moderator: created at a key it names.
    let moderator = json!({"repo": g, "space": members, "collection": format!("{NS}.role"), "rkey": "moderator",
        "record": {"$type": format!("{NS}.role"), "displayName": "Moderator", "description": "Keeps the peace.",
            "permissions": ["include:org.atgrp.authModerate", "space:*?collection=com.atproto.label.record"]}});
    expect(
        "createRecord a role at a key",
        &write(&members, "com.atproto.space.createRecord", moderator).await,
        200,
        json!({"uri": "<string>"}),
    );
    // `role grant` reads the role first.
    let uri = format!("{members}/{g}/{NS}.role/moderator");
    let q = form(&[("group", g), ("space", &members), ("uri", &uri)]);
    let heard = get(&alice, &int("listSpaceRecords"), &q).await;
    expect(
        "listSpaceRecords a role",
        &heard,
        200,
        json!({"records": [{"value": {"displayName": "Moderator"}}]}),
    );
    let role = json!({"repo": g, "space": members, "collection": format!("{NS}.role"), "rkey": "moderator",
        "record": {"$type": format!("{NS}.role"), "displayName": "Moderator", "permissions": ["include:org.atgrp.authModerate"], "canAssign": []}});
    expect(
        "putRecord a role",
        &write(&members, "com.atproto.space.putRecord", role).await,
        200,
        json!({"uri": "<string>"}),
    );
    // `member assign`.
    let assign = json!({"repo": g, "space": members, "collection": format!("{NS}.membership"), "rkey": bob.did,
        "record": {"$type": format!("{NS}.membership"), "roles": ["member", "moderator"], "createdAt": "2026-11-30T00:00:00Z"}});
    expect(
        "putRecord a membership",
        &write(&members, "com.atproto.space.putRecord", assign).await,
        200,
        json!({"uri": "<string>"}),
    );
    // `profile set` reads the record, then puts it back changed.
    let uri = format!("{meta}/{g}/{NS}.about/self");
    let q = form(&[("group", g), ("space", &meta), ("uri", &uri)]);
    let heard = get(&alice, &int("listSpaceRecords"), &q).await;
    expect(
        "listSpaceRecords the about",
        &heard,
        200,
        json!({"records": [{"value": {"displayName": "riders"}}]}),
    );
    let about = json!({"repo": g, "space": meta, "collection": format!("{NS}.about"), "rkey": "self",
        "record": {"$type": format!("{NS}.about"), "displayName": "Riders", "description": "We ride."}});
    expect(
        "putRecord the about",
        &write(&meta, "com.atproto.space.putRecord", about).await,
        200,
        json!({"uri": "<string>"}),
    );
    // `space create`, its policy the host's own type.
    let calendar = format!("at:space/{g}/com.example.calendar/3m2c4lsxwxk2a");
    let space = json!({"spaceType": "com.example.calendar", "skey": "3m2c4lsxwxk2a",
        "policy": {"grants": [{"role": "member", "read": true}], "$type": format!("{NS}.policy")}});
    let heard = write(&calendar, "com.atproto.space.createSpace", space).await;
    expect("createSpace", &heard, 200, json!("<object>"));
    // `invite send`, and `--undo`, which finds it by `listInvites`; with
    // none waiting, it says so and asks nothing.
    let inbox = inbox_of(&carol.did);
    let invite = json!({"repo": g, "space": inbox, "collection": format!("{NS}.invite"),
        "record": {"$type": format!("{NS}.invite"), "createdAt": "2026-11-30T00:00:00Z", "message": "Ride with us"}});
    expect(
        "createRecord an invite",
        &write(&inbox, "com.atproto.space.createRecord", invite).await,
        200,
        json!({"uri": "<string>"}),
    );
    let q = form(&[("group", g), ("limit", "100")]);
    let heard = get(&alice, &int("listInvites"), &q).await;
    expect(
        "listInvites",
        &heard,
        200,
        json!({"invites": [{"invitee": carol.did, "uri": "<string>"}]}),
    );
    let uri = heard.json()["invites"][0]["uri"]
        .as_str()
        .unwrap()
        .to_string();
    let rkey = uri.rsplit('/').next().unwrap();
    let undo =
        json!({"repo": g, "space": inbox, "collection": format!("{NS}.invite"), "rkey": rkey});
    expect(
        "deleteRecord an invite",
        &write(&inbox, "com.atproto.space.deleteRecord", undo).await,
        200,
        json!("<object>"),
    );
    // `mod label`, and `--undo`, which finds the label first.
    let label = json!({"repo": g, "space": members, "collection": "com.atproto.label.record",
        "record": {"$type": "com.atproto.label.record", "uri": carol.did, "val": "spam", "cts": "2026-11-30T00:00:00Z"}});
    expect(
        "createRecord a label",
        &write(&members, "com.atproto.space.createRecord", label).await,
        200,
        json!({"uri": "<string>"}),
    );
    let q = form(&[
        ("group", g),
        ("space", &members),
        ("collection", "com.atproto.label.record"),
        ("field", "uri"),
        ("equals", &carol.did),
        ("limit", "100"),
    ]);
    let found = json!({"records": [{"repo": g, "uri": "<string>", "value": {"uri": carol.did, "val": "spam"}}]});
    expect(
        "listSpaceRecords labels",
        &get(&alice, &int("listSpaceRecords"), &q).await,
        200,
        found,
    );

    // The tools' calls, their flags as fields, `group` added to each;
    // a list flag a repeated parameter.
    let q = form(&[("limit", "5"), ("group", g)]);
    expect(
        "listJoinRequests",
        &get(&alice, "org.atgrp.listJoinRequests", &q).await,
        200,
        json!({"requests": []}),
    );
    let q = form(&[
        ("status", "open"),
        ("tags", "a"),
        ("tags", "b"),
        ("limit", "5"),
        ("group", g),
    ]);
    expect(
        "querySubjects",
        &get(&alice, "org.atgrp.mod.querySubjects", &q).await,
        200,
        json!({"subjects": []}),
    );
    let q = form(&[("subject", &carol.did), ("sort", "newest"), ("group", g)]);
    expect(
        "querySubjectHistory",
        &get(&alice, "org.atgrp.mod.querySubjectHistory", &q).await,
        200,
        json!({"events": "<array>"}),
    );
    let update = json!({"subject": carol.did, "status": "open", "note": "Watching", "addTags": ["a"], "removeTags": ["b"], "group": g});
    expect(
        "updateSubject",
        &call(&alice, "org.atgrp.mod.updateSubject", update).await,
        200,
        json!("<object>"),
    );
    let define = json!({"label": "off-topic", "name": "Off topic", "description": "Not about riding.", "severity": "inform",
        "blurs": "none", "defaultSetting": "warn", "adultOnly": false, "group": g});
    expect(
        "putLabelDefinition",
        &call(&alice, &int("putLabelDefinition"), define).await,
        200,
        json!("<object>"),
    );
    let undefine = json!({"label": "off-topic", "group": g});
    expect(
        "deleteLabelDefinition",
        &call(&alice, &int("deleteLabelDefinition"), undefine).await,
        200,
        json!("<object>"),
    );
    let deny = json!({"member": carol.did, "group": g});
    refused(
        "denyJoinRequest with none",
        &call(&alice, "org.atgrp.denyJoinRequest", deny).await,
        400,
        "JoinRequestNotFound",
    );
    expect(
        "deactivateGroup",
        &call(&alice, &int("deactivateGroup"), json!({"group": g})).await,
        200,
        json!("<object>"),
    );
    expect(
        "activateGroup",
        &call(&alice, &int("activateGroup"), json!({"group": g})).await,
        200,
        json!("<object>"),
    );
    // A group under the host's domain keeps its address there.
    let renamed = json!({"handle": "riders2.groups.test", "group": g});
    refused(
        "updateGroupHandle",
        &call(&alice, &int("updateGroupHandle"), renamed).await,
        400,
        "UnsupportedDomain",
    );
    // `account import` asks first.
    let q = form(&[("did", &carol.did)]);
    let heard = get(&carol, &int("checkImport"), &q).await;
    expect("checkImport", &heard, 200, json!("<object>"));
    // `group delete`.
    let heard = call(&alice, &int("deleteGroup"), json!({"group": g})).await;
    expect("deleteGroup", &heard, 200, json!({"tombstoned": "<bool>"}));

    // `admin logs` and `admin stats`, for the host's operators.
    let (alice, h) = operated(&[]).await;
    let h = &h;
    let lxm = int("getLogs");
    let q = form(&[("level", "info"), ("limit", "10")]);
    let heard = send(
        h,
        "GET",
        &xrpc(&lxm, &q),
        &[auth_for(&alice, &h.host.config.service_did, &lxm)],
        Body::Empty,
    )
    .await;
    expect(
        "getLogs",
        &heard,
        200,
        json!({"lines": {"<every>": {"line": "<some>"}}}),
    );
    let lxm = int("getStats");
    let heard = send(
        h,
        "GET",
        &xrpc(&lxm, "days=7"),
        &[auth_for(&alice, &h.host.config.service_did, &lxm)],
        Body::Empty,
    )
    .await;
    let stats = json!({"host": {"groups": "<number>", "deactivated": "<number>", "spaces": "<number>", "blobBytes": "<number>"},
        "days": "<array>", "routes": "<array>", "tools": "<array>"});
    expect("getStats", &heard, 200, stats);

    // `admin invite-code create`, `list` and `create <code> --undo`;
    // `admin founder add`, `add --undo` and `list`, a person named by
    // DID asking nothing more; and `--invite-code` on `group create`,
    // `group move` and `account import`, redeemed first.
    let [bob, carol, _] = people(h).await;
    let as_op = |nsid: &str| [auth_for(&alice, &h.host.config.service_did, nsid)];
    let lxm = int("createInviteCode");
    let made = Body::Json(json!({"useCount": 1}));
    let heard = send(h, "POST", &xrpc(&lxm, ""), &as_op(&lxm), made).await;
    expect("createInviteCode", &heard, 200, json!({"code": "<string>"}));
    let code = heard.json()["code"].as_str().unwrap().to_string();
    let lxm = int("listInviteCodes");
    let q = form(&[("limit", "10")]);
    let heard = send(h, "GET", &xrpc(&lxm, &q), &as_op(&lxm), Body::Empty).await;
    let codes = json!({"codes": {"<every>": {"code": "<string>", "useCount": "<number>",
        "disabled": "<bool>", "createdAt": "<string>", "uses": "<array>"}}});
    expect("listInviteCodes", &heard, 200, codes);
    let lxm = int("redeemInviteCode");
    let heard = send(
        h,
        "POST",
        &xrpc(&lxm, ""),
        &[bearer(h, &bob, &lxm)],
        Body::Json(json!({"code": code})),
    )
    .await;
    expect("redeemInviteCode", &heard, 200, json!("<object>"));
    let lxm = int("disableInviteCode");
    let body = Body::Json(json!({"code": code}));
    let heard = send(h, "POST", &xrpc(&lxm, ""), &as_op(&lxm), body).await;
    expect("disableInviteCode", &heard, 200, json!("<object>"));
    for name in ["addFounder", "removeFounder", "addFounder"] {
        let lxm = int(name);
        let body = Body::Json(json!({"did": carol.did}));
        let heard = send(h, "POST", &xrpc(&lxm, ""), &as_op(&lxm), body).await;
        expect(name, &heard, 200, json!("<object>"));
    }
    let lxm = int("listFounders");
    let q = form(&[("limit", "10")]);
    let heard = send(h, "GET", &xrpc(&lxm, &q), &as_op(&lxm), Body::Empty).await;
    let founders = json!({"founders": [
        {"did": carol.did, "admittedAt": "<string>", "admittedBy": alice.did},
        {"did": bob.did, "admittedAt": "<string>", "inviteCode": code},
    ]});
    expect("listFounders", &heard, 200, founders);
}

// MCP clients (an assistant connecting to `/mcp`, as the e2e's
// `McpClient` does): the two metadata documents, registration, the
// authorization a member approves in the console, the token, and
// JSON-RPC over POST with a bearer token.

#[tokio::test]
async fn an_mcp_client() {
    let h = &start(&[], false).await;
    let r = riders(h, "approval").await;
    let (g, alice) = (r.did.as_str(), &r.alice);
    let back = "http://127.0.0.1:4321/callback";

    let heard = send(
        h,
        "GET",
        "/.well-known/oauth-protected-resource/mcp",
        &[],
        Body::Empty,
    )
    .await;
    let resource = json!({"resource": "https://host.test/mcp", "authorization_servers": ["https://host.test/mcp"]});
    expect("oauth-protected-resource/mcp", &heard, 200, resource);
    let heard = send(
        h,
        "GET",
        "/.well-known/oauth-authorization-server/mcp",
        &[],
        Body::Empty,
    )
    .await;
    let server = json!({"authorization_endpoint": "https://host.test/mcp/authorize",
        "token_endpoint": "https://host.test/mcp/token", "registration_endpoint": "https://host.test/mcp/register"});
    expect("oauth-authorization-server/mcp", &heard, 200, server);
    let register = json!({"client_name": "Claude", "redirect_uris": [back]});
    let heard = send(h, "POST", "/mcp/register", &[], Body::Json(register)).await;
    expect("register", &heard, 201, json!({"client_id": "<string>"}));
    let client = heard.json()["client_id"].as_str().unwrap().to_string();

    // The browser to the host, which sends it on to the console, where
    // Alice approves; then the code for tokens.
    let verifier = jose::random(32);
    let challenge = jose::sha256(&verifier);
    let q = form(&[
        ("response_type", "code"),
        ("client_id", &client),
        ("redirect_uri", back),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", "st4te"),
        ("resource", "https://host.test/mcp"),
    ]);
    let heard = send(h, "GET", &format!("/mcp/authorize?{q}"), &[], Body::Empty).await;
    assert_eq!(heard.status, 303, "authorize");
    let to = heard.header("location").unwrap();
    assert!(
        to.starts_with("https://host.test/authorize?request_uri="),
        "{to}"
    );
    let request_uri = param(to, "request_uri").unwrap();
    let q = form(&[("requestUri", &request_uri)]);
    let heard = send(
        h,
        "GET",
        &xrpc(&format!("{INTERNAL}.getAuthorization"), &q),
        &console(h, alice),
        Body::Empty,
    )
    .await;
    expect("getAuthorization", &heard, 200, json!("<object>"));
    let approve = json!({"requestUri": request_uri, "group": g});
    let heard = send(
        h,
        "POST",
        &xrpc(&format!("{INTERNAL}.approveAuthorization"), ""),
        &console(h, alice),
        Body::Json(approve),
    )
    .await;
    expect(
        "approveAuthorization",
        &heard,
        200,
        json!({"redirectUrl": "<string>"}),
    );
    let redirect = heard.json()["redirectUrl"].as_str().unwrap().to_string();
    assert_eq!(param(&redirect, "state").as_deref(), Some("st4te"));
    let code = param(&redirect, "code").unwrap();
    let exchange = vec![
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", back),
        ("code_verifier", verifier.as_str()),
        ("client_id", client.as_str()),
    ];
    let exchange = exchange
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let heard = send(h, "POST", "/mcp/token", &[], Body::Form(exchange)).await;
    let tokens = json!({"access_token": "<string>", "token_type": "Bearer", "expires_in": 3600, "refresh_token": "<string>"});
    expect("token", &heard, 200, tokens);
    let token = heard.json()["access_token"].as_str().unwrap().to_string();
    let refresh = heard.json()["refresh_token"].as_str().unwrap().to_string();

    let rpc = |message: Json| {
        let headers = [
            ("authorization", format!("Bearer {token}")),
            ("accept", "application/json, text/event-stream".into()),
        ];
        async move { send(h, "POST", "/mcp", &headers, Body::Json(message)).await }
    };
    let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "Claude", "version": "1"}}});
    let started = json!({"result": {"protocolVersion": "2025-06-18", "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": "group-host", "version": "<string>"}}});
    expect("initialize", &rpc(init).await, 200, started);
    let heard = rpc(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    assert_eq!(
        (heard.status, heard.body.len()),
        (202, 0),
        "notifications/initialized"
    );
    let heard = rpc(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).await;
    expect(
        "tools/list",
        &heard,
        200,
        json!({"result": {"tools": {"<every>": {"name": "<string>", "description": "<string>", "inputSchema": "<object>"}}}}),
    );
    let names: Vec<String> = heard.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().into())
        .collect();
    assert!(
        names.contains(&"group_show".to_string()) && names.contains(&"member_list".to_string()),
        "{names:?}"
    );
    expect(
        "ping",
        &rpc(json!({"jsonrpc": "2.0", "id": 2, "method": "ping"})).await,
        200,
        json!({"result": {}}),
    );
    let call = |id: u64, name: &str, arguments: Json| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let shown = json!({"result": {"content": [{"type": "text", "text": "<string>"}], "structuredContent": {"group": {"did": g}}}});
    expect(
        "group_show",
        &rpc(call(3, "group_show", json!({}))).await,
        200,
        shown,
    );
    let listed = json!({"result": {"structuredContent": {"members": {"<every>": {"actor": {"did": "<string>"}}}}}});
    expect(
        "member_list",
        &rpc(call(4, "member_list", json!({"limit": 5}))).await,
        200,
        listed,
    );
    let extra = rpc(call(
        5,
        "invite_list",
        json!({"limit": 5, "also": ["a", "b"]}),
    ))
    .await;
    expect(
        "invite_list, more than it takes",
        &extra,
        200,
        json!({"result": {"structuredContent": {"invites": []}}}),
    );
    let unknown = rpc(call(6, "no_such_tool", json!({}))).await;
    expect(
        "an unknown tool",
        &unknown,
        200,
        json!({"error": {"code": -32602}}),
    );
    let heard = rpc(json!({"jsonrpc": "2.0", "id": 7, "method": "resources/list"})).await;
    expect(
        "an unknown method",
        &heard,
        200,
        json!({"error": {"code": -32601}}),
    );
    let heard = send(
        h,
        "POST",
        "/mcp",
        &[],
        Body::Json(json!({"jsonrpc": "2.0", "id": 8, "method": "ping"})),
    )
    .await;
    assert_eq!(heard.status, 401, "no token");
    let challenge = heard.header("www-authenticate").unwrap();
    assert!(
        challenge.contains(
            "resource_metadata=\"https://host.test/.well-known/oauth-protected-resource/mcp\""
        ),
        "{challenge}"
    );

    let refresh = vec![
        ("grant_type".into(), "refresh_token".into()),
        ("refresh_token".into(), refresh),
        ("client_id".into(), client),
    ];
    let heard = send(h, "POST", "/mcp/token", &[], Body::Form(refresh)).await;
    expect(
        "refresh",
        &heard,
        200,
        json!({"access_token": "<string>", "refresh_token": "<string>"}),
    );
}

// The example apps (examples/): reading a group signed out and signed in
// as the group, through @atproto/oauth-client-node and
// @atproto/lex-space; and joining one through the person's PDS.

#[tokio::test]
async fn the_example_apps() {
    let h = &start(&[], false).await;
    let r = riders(h, "approval").await;
    let (g, alice, carol) = (r.did.as_str(), &r.alice, &r.carol);
    let (meta, members) = (r.meta(), r.members());

    // join-a-group asks the host its DID, then sends `requestJoin` to the
    // person's PDS, which proxies it here with service auth.
    let heard = send(
        h,
        "GET",
        "/xrpc/com.atproto.server.describeServer",
        &[],
        Body::Empty,
    )
    .await;
    expect(
        "describeServer",
        &heard,
        200,
        json!({"did": h.host.config.service_did}),
    );
    let lxm = "org.atgrp.requestJoin";
    let headers = [proxied(h, carol, lxm)];
    let heard = send(
        h,
        "POST",
        &xrpc(lxm, ""),
        &headers,
        Body::Json(json!({"group": g, "message": "Hi"})),
    )
    .await;
    expect(
        "requestJoin through a PDS",
        &heard,
        200,
        json!({"status": "pending"}),
    );

    // read-a-group, signed out: a credential for meta, which anyone may
    // read, and none for members.
    let key = Keypair::generate(Curve::P256);
    let ask = json!({"space": meta, "credentialKey": key.public().did_key()});
    let heard = send(
        h,
        "POST",
        "/xrpc/com.atproto.space.authorizeSpaceSync",
        &[],
        Body::Json(ask),
    )
    .await;
    expect(
        "authorizeSpaceSync meta signed out",
        &heard,
        200,
        json!({"credential": "<string>"}),
    );
    let credential = heard.json()["credential"].as_str().unwrap().to_string();
    let q = form(&[("repo", g), ("space", &meta)]);
    let heard = send(
        h,
        "GET",
        &xrpc("com.atproto.space.listRecords", &q),
        &credentialed(&credential, &key, g),
        Body::Empty,
    )
    .await;
    let records = json!({"records": {"<every>": {"collection": "<string>", "rkey": "<string>", "value": "<object>"}}});
    expect("listRecords meta", &heard, 200, records.clone());
    let ask = json!({"space": members, "credentialKey": key.public().did_key()});
    let heard = send(
        h,
        "POST",
        "/xrpc/com.atproto.space.authorizeSpaceSync",
        &[],
        Body::Json(ask),
    )
    .await;
    refused(
        "authorizeSpaceSync members signed out",
        &heard,
        400,
        "SpaceNotFound",
    );

    // Signed in as the group: the loopback client, Alice approving in the
    // console, the token naming her as `member`.
    let scope = "atproto space:org.atgrp.meta?action=read space:org.atgrp.members?action=read rpc:org.atgrp.listJoinRequests?aud=*";
    let app = App::loopback(scope);
    let heard = send(
        h,
        "GET",
        "/.well-known/oauth-protected-resource",
        &[],
        Body::Empty,
    )
    .await;
    expect(
        "oauth-protected-resource",
        &heard,
        200,
        json!({"resource": "https://host.test", "authorization_servers": ["https://host.test"]}),
    );
    let heard = send(
        h,
        "GET",
        "/.well-known/oauth-authorization-server",
        &[],
        Body::Empty,
    )
    .await;
    let server = json!({"issuer": "https://host.test", "pushed_authorization_request_endpoint": "https://host.test/oauth/par",
        "token_endpoint": "https://host.test/oauth/token", "authorization_endpoint": "https://host.test/oauth/authorize",
        "require_pushed_authorization_requests": true, "dpop_signing_alg_values_supported": "<array>"});
    expect("oauth-authorization-server", &heard, 200, server);
    let challenge = jose::sha256(&app.verifier);
    let pushed = app.request(
        &challenge,
        &[
            ("redirect_uri", REDIRECT),
            ("scope", scope),
            ("login_hint", g),
        ],
    );
    let said = app.post(h, "/oauth/par", &pushed).await;
    assert_eq!(said.status, 201, "par: {}", said.body);
    let request_uri = said.body["request_uri"].as_str().unwrap().to_string();
    let q = form(&[("client_id", &app.id), ("request_uri", &request_uri)]);
    let heard = send(h, "GET", &format!("/oauth/authorize?{q}"), &[], Body::Empty).await;
    let to = heard.header("location").unwrap_or_default();
    assert!(
        heard.status / 100 == 3 && to.starts_with("https://host.test/authorize?"),
        "authorize: {} {to}",
        heard.status
    );
    let approve = json!({"requestUri": request_uri, "group": g});
    let heard = send(
        h,
        "POST",
        &xrpc(&format!("{INTERNAL}.approveAuthorization"), ""),
        &console(h, alice),
        Body::Json(approve),
    )
    .await;
    expect(
        "approveAuthorization",
        &heard,
        200,
        json!({"redirectUrl": "<string>"}),
    );
    let said = app
        .exchange(h, heard.json()["redirectUrl"].as_str().unwrap())
        .await;
    assert_eq!(said.status, 200, "token: {}", said.body);
    assert_eq!(
        (said.body["sub"].as_str(), said.body["member"].as_str()),
        (Some(g), Some(alice.did.as_str()))
    );
    let token = said.body["access_token"].as_str().unwrap().to_string();

    // A delegation token for members, a credential for it, the read.
    let target = xrpc(
        "com.atproto.space.getDelegationToken",
        &form(&[("space", &members)]),
    );
    let heard = as_group(h, &app, &token, "GET", &target, || Body::Empty).await;
    expect(
        "getDelegationToken",
        &heard,
        200,
        json!({"token": "<string>"}),
    );
    let delegation = heard.json()["token"].as_str().unwrap().to_string();
    let ask = json!({"space": members, "credentialKey": key.public().did_key(), "delegationToken": delegation});
    let heard = send(
        h,
        "POST",
        "/xrpc/com.atproto.space.authorizeSpaceSync",
        &[],
        Body::Json(ask),
    )
    .await;
    expect(
        "authorizeSpaceSync members",
        &heard,
        200,
        json!({"credential": "<string>"}),
    );
    let credential = heard.json()["credential"].as_str().unwrap().to_string();
    let q = form(&[("repo", g), ("space", &members)]);
    let heard = send(
        h,
        "GET",
        &xrpc("com.atproto.space.listRecords", &q),
        &credentialed(&credential, &key, g),
        Body::Empty,
    )
    .await;
    expect("listRecords members", &heard, 200, records);
    let listed = heard.json();
    let held: Vec<&str> = listed["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["collection"].as_str().unwrap())
        .collect();
    assert!(
        held.contains(&"org.atgrp.membership") && held.contains(&"org.atgrp.role"),
        "{held:?}"
    );
    // The host's own method, the session naming the group.
    let heard = as_group(
        h,
        &app,
        &token,
        "GET",
        "/xrpc/org.atgrp.listJoinRequests",
        || Body::Empty,
    )
    .await;
    expect(
        "listJoinRequests as the group",
        &heard,
        200,
        json!({"requests": [{"member": carol.did, "message": "Hi"}]}),
    );
    // Signing out.
    let said = app
        .post(h, "/oauth/revoke", &[("token", token.as_str())])
        .await;
    assert_eq!(said.status, 200, "revoke: {}", said.body);
}

// Grain (~/code/grain, crates/grain-serve/src/groups): a confidential
// OAuth client of the host that an admin connects their group to; as the
// group, it renews its session, reads who asked to join, and buys
// credentials, told of changes, to read the group's spaces; it reads the
// group's repo as any PDS's; and its views (through HUD, at a member's
// PDS) call the host's methods by the PDS's proxy.

/// Grain's client metadata, served: its client ID, and the key it signs
/// its assertions with.
async fn grain_client(scope: &str) -> (String, Arc<Keypair>) {
    let key = Arc::new(Keypair::generate(Curve::P256));
    let doc: Arc<Mutex<Json>> = Arc::default();
    let router = axum::Router::new()
        .route(
            "/oauth/group-client-metadata.json",
            axum::routing::get(
                |axum::extract::State(doc): axum::extract::State<Arc<Mutex<Json>>>| async move {
                    axum::Json(doc.lock().unwrap().clone())
                },
            ),
        )
        .with_state(doc.clone());
    let url = serve(router).await;
    let id = format!("{url}/oauth/group-client-metadata.json");
    let mut jwk = jose::jwk(&key.public());
    jwk["kid"] = json!("grain");
    jwk["use"] = json!("sig");
    *doc.lock().unwrap() = json!({
        "client_id": id,
        "client_name": "grain",
        "client_uri": url,
        "application_type": "web",
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "redirect_uris": [WEB_REDIRECT],
        "scope": scope,
        "token_endpoint_auth_method": "private_key_jwt",
        "token_endpoint_auth_signing_alg": "ES256",
        "dpop_bound_access_tokens": true,
        "jwks": {"keys": [jwk]},
    });
    (id, key)
}

#[tokio::test]
async fn grain() {
    let h = &start_reachable(&[]).await;
    let r = riders(h, "approval").await;
    let (g, alice, bob, carol) = (r.did.as_str(), &r.alice, &r.bob, &r.carol);
    let (meta, members) = (r.meta(), r.members());
    let pool = format!("at:space/{g}/social.grain.group.pool/self");
    let policy = json!({"$type": format!("{NS}.policy"), "grants": [{"role": "member", "read": true, "write": true}]});
    common::oauth::make_space(h, alice, g, "social.grain.group.pool", "self", policy).await;
    let blob = common::oauth::give_avatar(h, alice, g, "Riders", PNG).await;
    let issuer = h.host.config.public_url.clone();

    // Connecting: discovery, the pushed request with Grain's assertion,
    // Alice approving, the code for tokens.
    let scope = "atproto space:org.atgrp.meta?action=read space:org.atgrp.members?action=read space:social.grain.group.pool?action=read rpc:org.atgrp.listJoinRequests?aud=*";
    let (id, key) = grain_client(scope).await;
    let mut app = App::new(&id);
    app.redirect_uri = WEB_REDIRECT;
    let (assert_id, assert_key) = (id.clone(), key.clone());
    app.assert = Some(Box::new(move |h: &Running| {
        let claims = json!({"iss": assert_id, "sub": assert_id, "aud": h.host.config.public_url,
            "jti": jose::random(12), "iat": now(), "exp": now() + 60});
        vec![
            (
                "client_assertion_type".into(),
                "urn:ietf:params:oauth:client-assertion-type:jwt-bearer".into(),
            ),
            (
                "client_assertion".into(),
                jose::sign(&assert_key, &json!({"kid": "grain"}), &claims),
            ),
        ]
    }));
    let heard = send(
        h,
        "GET",
        "/.well-known/oauth-protected-resource",
        &[],
        Body::Empty,
    )
    .await;
    assert_eq!(heard.header("content-type"), Some("application/json"));
    expect(
        "oauth-protected-resource",
        &heard,
        200,
        json!({"resource": issuer, "authorization_servers": [issuer]}),
    );
    let heard = send(
        h,
        "GET",
        "/.well-known/oauth-authorization-server",
        &[],
        Body::Empty,
    )
    .await;
    let server = json!({
        "issuer": issuer,
        "require_pushed_authorization_requests": true,
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": true,
        "response_types_supported": "<array>",
        "grant_types_supported": "<array>",
        "code_challenge_methods_supported": "<array>",
        "token_endpoint_auth_methods_supported": "<array>",
        "token_endpoint_auth_signing_alg_values_supported": "<array>",
    });
    expect("oauth-authorization-server", &heard, 200, server);
    let listed = heard.json();
    for (field, needs) in [
        ("grant_types_supported", "refresh_token"),
        ("token_endpoint_auth_methods_supported", "private_key_jwt"),
        ("token_endpoint_auth_methods_supported", "none"),
        ("token_endpoint_auth_signing_alg_values_supported", "ES256"),
        ("code_challenge_methods_supported", "S256"),
    ] {
        assert!(
            listed[field].as_array().unwrap().contains(&json!(needs)),
            "{field} lacks {needs}"
        );
    }
    assert_ne!(listed["require_request_uri_registration"], false);
    let challenge = jose::sha256(&app.verifier);
    let pushed = app.request(
        &challenge,
        &[
            ("redirect_uri", WEB_REDIRECT),
            ("scope", scope),
            ("login_hint", g),
        ],
    );
    let said = app.post(h, "/oauth/par", &pushed).await;
    assert_eq!(said.status, 201, "par: {}", said.body);
    assert!(
        said.body["expires_in"].as_u64().is_some_and(|s| s > 0),
        "{}",
        said.body
    );
    let request_uri = said.body["request_uri"].as_str().unwrap().to_string();
    let approve = json!({"requestUri": request_uri, "group": g});
    let heard = send(
        h,
        "POST",
        &xrpc(&format!("{INTERNAL}.approveAuthorization"), ""),
        &console(h, alice),
        Body::Json(approve),
    )
    .await;
    let redirect = heard.json()["redirectUrl"].as_str().unwrap().to_string();
    assert_eq!(param(&redirect, "iss").as_deref(), Some(issuer.as_str()));
    let said = app.exchange(h, &redirect).await;
    assert_eq!(said.status, 200, "token: {}", said.body);
    let tokens = &said.body;
    assert_eq!(
        (tokens["token_type"].as_str(), tokens["sub"].as_str()),
        (Some("DPoP"), Some(g))
    );
    assert_eq!(tokens["member"].as_str(), Some(alice.did.as_str()));
    assert!(
        tokens["scope"]
            .as_str()
            .unwrap()
            .split(' ')
            .any(|s| s == "atproto"),
        "{tokens}"
    );
    assert!(
        tokens.get("id_token").is_none() && tokens["expires_in"].is_number(),
        "{tokens}"
    );
    let token = tokens["access_token"].as_str().unwrap().to_string();
    let refresh = tokens["refresh_token"].as_str().unwrap().to_string();

    // Each minute: the session still holds.
    let heard = as_group(
        h,
        &app,
        &token,
        "GET",
        "/xrpc/com.atproto.server.getSession",
        || Body::Empty,
    )
    .await;
    assert_eq!(heard.status, 200, "getSession: {:?}", heard.json());
    // Who asked to join, the session naming the group, a page at a time.
    let lxm = "org.atgrp.requestJoin";
    let asked = json!({"group": g, "message": "Me too"});
    send(
        h,
        "POST",
        &xrpc(lxm, ""),
        &[proxied(h, carol, lxm)],
        Body::Json(asked),
    )
    .await;
    let target = xrpc("org.atgrp.listJoinRequests", "limit=100");
    let heard = as_group(h, &app, &token, "GET", &target, || Body::Empty).await;
    let requests =
        json!({"requests": [{"member": carol.did, "createdAt": "<string>", "message": "Me too"}]});
    expect("listJoinRequests", &heard, 200, requests);

    // A credential for each space, told of its changes; then its reads,
    // in Grain's order, its four headers each time.
    let (notify, told) = endpoint().await;
    let mut credentials = Vec::new();
    for space in [&meta, &members, &pool] {
        let target = xrpc(
            "com.atproto.space.getDelegationToken",
            &form(&[("space", space)]),
        );
        let heard = as_group(h, &app, &token, "GET", &target, || Body::Empty).await;
        expect(
            "getDelegationToken",
            &heard,
            200,
            json!({"token": "<string>"}),
        );
        let delegation = heard.json()["token"].as_str().unwrap().to_string();
        let key = Keypair::generate(Curve::P256);
        let ask = json!({"space": space, "credentialKey": key.public().did_key(), "delegationToken": delegation,
            "notify": {"endpoint": notify, "token": jose::random(32)}});
        let heard = send(
            h,
            "POST",
            "/xrpc/com.atproto.space.authorizeSpaceSync",
            &[],
            Body::Json(ask),
        )
        .await;
        expect(
            "authorizeSpaceSync, told",
            &heard,
            200,
            json!({"credential": "<string>"}),
        );
        credentials.push((
            heard.json()["credential"].as_str().unwrap().to_string(),
            key,
        ));
    }
    assert_eq!(told.asked.lock().unwrap().len(), 3, "confirmRegistration");
    let read = |nsid: &str, query: String, at: usize| {
        let (credential, key) = &credentials[at];
        let headers = credentialed(credential, key, g);
        let target = xrpc(nsid, &query);
        async move { send(h, "GET", &target, &headers, Body::Empty).await }
    };
    let records = json!({"records": {"<every>": {"collection": "<string>", "rkey": "<string>", "value": "<object>"}}});
    let heard = read(
        "com.atproto.space.listRecords",
        form(&[("repo", g), ("limit", "100"), ("space", &meta)]),
        0,
    )
    .await;
    expect("listRecords meta", &heard, 200, records.clone());
    let about = heard.json()["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["collection"] == "org.atgrp.about")
        .cloned();
    assert_eq!(
        about.unwrap()["value"]["avatar"]["ref"]["$link"],
        blob["ref"]["$link"]
    );
    let heard = read(
        "com.atproto.space.listRecords",
        form(&[("repo", g), ("limit", "100"), ("space", &members)]),
        1,
    )
    .await;
    expect("listRecords members", &heard, 200, records.clone());
    let roles: Vec<String> = heard.json()["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["collection"] == "org.atgrp.membership")
        .map(|r| r["rkey"].as_str().unwrap().into())
        .collect();
    assert!(
        roles.contains(&bob.did) && roles.contains(&alice.did),
        "{roles:?}"
    );
    let q = form(&[
        ("repo", g),
        ("limit", "100"),
        ("collection", "com.atproto.label.record"),
        ("space", &pool),
    ]);
    expect(
        "listRecords pool labels",
        &read("com.atproto.space.listRecords", q, 2).await,
        200,
        json!({"records": []}),
    );
    let q = form(&[("limit", "100"), ("space", &pool)]);
    let writers = json!({"repos": {"<every>": {"$type": "<string>", "repo": "<string>"}}});
    expect(
        "listWriters pool",
        &read("com.atproto.space.listWriters", q, 2).await,
        200,
        writers.clone(),
    );
    let q = form(&[("limit", "100"), ("space", &members)]);
    expect(
        "listWriters members",
        &read("com.atproto.space.listWriters", q, 1).await,
        200,
        writers,
    );
    let cid = blob["ref"]["$link"].as_str().unwrap();
    let heard = read(
        "com.atproto.space.getBlob",
        form(&[("space", &meta), ("repo", g), ("cid", cid)]),
        0,
    )
    .await;
    assert_eq!(
        (heard.status, heard.header("content-type")),
        (200, Some("image/png")),
        "getBlob"
    );
    assert_eq!(heard.body, PNG);
    // Signed out of a group it never connected: meta, with no token.
    let key = Keypair::generate(Curve::P256);
    let ask = json!({"space": meta, "credentialKey": key.public().did_key()});
    let heard = send(
        h,
        "POST",
        "/xrpc/com.atproto.space.authorizeSpaceSync",
        &[],
        Body::Json(ask),
    )
    .await;
    expect(
        "authorizeSpaceSync signed out",
        &heard,
        200,
        json!({"credential": "<string>"}),
    );

    // Renewing, then giving the session back.
    let said = app.refresh(h, &refresh).await;
    assert_eq!(said.status, 200, "refresh: {}", said.body);
    assert_eq!(
        (said.body["token_type"].as_str(), said.body["sub"].as_str()),
        (Some("DPoP"), Some(g))
    );
    let refresh = said.body["refresh_token"].as_str().unwrap().to_string();
    let said = app
        .post(h, "/oauth/revoke", &[("token", refresh.as_str())])
        .await;
    assert_eq!(said.status, 200, "revoke: {}", said.body);

    // The group's repo, as any PDS's: its handle by the host's name for
    // it, its repo whole (the DID as written). Its status is not served:
    // Grain, asking after a group Jetstream says was deleted, reads the
    // account as unknown and asks again later.
    let heard = send(
        h,
        "GET",
        "/.well-known/atproto-did",
        &[("host", "riders.groups.test".into())],
        Body::Empty,
    )
    .await;
    assert_eq!(
        (heard.status, String::from_utf8_lossy(&heard.body).trim()),
        (200, g),
        "atproto-did"
    );
    let heard = send(
        h,
        "GET",
        &format!("/xrpc/com.atproto.sync.getRepo?did={g}"),
        &[],
        Body::Empty,
    )
    .await;
    assert_eq!(
        (heard.status, heard.header("content-type")),
        (200, Some("application/vnd.ipld.car")),
        "getRepo"
    );
    let heard = send(
        h,
        "GET",
        &xrpc("com.atproto.sync.getRepoStatus", &form(&[("did", g)])),
        &[],
        Body::Empty,
    )
    .await;
    // Read by `accounts::gone` (atproto_client::sync::repo_status): an
    // active group, at its head's revision.
    let rev = h.host.store.head(g).unwrap().unwrap().rev;
    expect(
        "getRepoStatus",
        &heard,
        200,
        json!({"active": true, "rev": rev}),
    );

    // The views, at a member's PDS, which proxies each call here.
    let view = |who: &Authority, method: &str, nsid: &str, query: &str, input: Option<Json>| {
        let headers = [proxied(h, who, nsid), ("accept", "application/json".into())];
        let (method, target) = (method.to_string(), xrpc(nsid, query));
        let body = input.map_or(Body::Empty, Body::Json);
        async move { send(h, &method, &target, &headers, body).await }
    };
    let invites = format!("{INTERNAL}.getActorInvites");
    expect(
        "getActorInvites",
        &view(carol, "GET", &invites, "", None).await,
        200,
        json!({"invites": []}),
    );
    let q = form(&[("group", g)]);
    expect(
        "getActorInvites in a group",
        &view(carol, "GET", &invites, &q, None).await,
        200,
        json!({"invites": []}),
    );
    let mine = json!({"group": g});
    let heard = view(
        carol,
        "POST",
        "org.atgrp.cancelJoinRequest",
        "",
        Some(mine.clone()),
    )
    .await;
    expect("cancelJoinRequest", &heard, 200, json!("<none>"));
    let heard = view(
        carol,
        "POST",
        "org.atgrp.requestJoin",
        "",
        Some(mine.clone()),
    )
    .await;
    expect("requestJoin", &heard, 200, json!({"status": "pending"}));
    let rule = json!({"repo": g, "space": members, "collection": format!("{NS}.rule"), "rkey": "3m2c4lsxwxk2b",
        "record": {"$type": format!("{NS}.rule"), "title": "Ride safe", "text": "Helmets on."}});
    let app = App::new("console");
    let token = console_token(h, &app, alice, g, &members).await;
    as_group(
        h,
        &app,
        &token,
        "POST",
        "/xrpc/com.atproto.space.putRecord",
        || Body::Json(rule.clone()),
    )
    .await;
    // A member reports a gallery, and again citing a rule by its URI in
    // the members space, as Grain names one.
    let gallery = format!("at://{}/social.grain.gallery/3m2c4lsxwxk2a", bob.did);
    let cid = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm";
    let report = json!({"group": g, "subject": gallery, "cid": cid, "reasonType": "org.atgrp.mod.defs#reasonOther", "reason": "Not ours"});
    let heard = view(
        alice,
        "POST",
        "org.atgrp.mod.submitReport",
        "",
        Some(report),
    )
    .await;
    expect(
        "submitReport a gallery",
        &heard,
        200,
        json!({"eventId": "<string>", "createdAt": "<string>"}),
    );
    let rule = format!("{members}/{g}/{NS}.rule/3m2c4lsxwxk2b");
    let report = json!({"group": g, "subject": gallery, "cid": cid, "reasonType": "org.atgrp.mod.defs#reasonViolation", "rule": rule});
    let heard = view(
        alice,
        "POST",
        "org.atgrp.mod.submitReport",
        "",
        Some(report),
    )
    .await;
    expect(
        "submitReport naming a rule",
        &heard,
        200,
        json!({"eventId": "<string>"}),
    );
    let heard = view(bob, "POST", "org.atgrp.leaveGroup", "", Some(mine)).await;
    expect("leaveGroup", &heard, 200, json!("<none>"));
}
