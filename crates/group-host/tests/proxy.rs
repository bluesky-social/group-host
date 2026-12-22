//! An app signed in as a group calling other services through the host,
//! as `atproto-proxy` asks, and asking it for service auth: each call
//! signed as the group, as far as the token's scope and its member's
//! roles reach.

mod common;

use atproto::keys::{Curve, Keypair};
use atproto::lexicon::SCHEMA_COLLECTION;
use atproto::mst::Tree;
use atproto::{Cid, Commit, car, did, drisl, service_auth};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing;
use axum::{Json, Router};
use common::groups::*;
use common::oauth::{App, Said, approve};
use common::spaces::*;
use common::{Running, serve, start, start_reachable};
use group_host::group::members_space;
use group_host::permission_sets::included;
use group_host::repo::Write;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

const SERVICE: &str = "did:web:grain.test";
const APPVIEW: &str = "did:web:grain.test#grain_appview";
const SET: &str = "test.grain.authFull";
const INCLUDE: &str = "include:test.grain.authFull?aud=did:web:grain.test%23grain_appview";

/// A call the service took: its method, NSID, query, the headers it
/// was sent and its body, and the service auth it carried, checked.
#[derive(Clone, Debug)]
struct Took {
    method: String,
    nsid: String,
    query: HashMap<String, String>,
    headers: HeaderMap,
    body: Vec<u8>,
    claims: service_auth::Claims,
}

/// Grain's AppView, faked: its DID document, the DNS of its lexicons, the
/// repo they are published in, and its methods, each checking the service
/// auth it is sent against the document of whoever signed it.
#[derive(Default)]
struct Service {
    url: Mutex<String>,
    plc: Mutex<String>,
    took: Mutex<Vec<Took>>,
}

fn set() -> Value {
    json!({
        "type": "permission-set",
        "title": "Grain test",
        "detail": "Everything Grain does",
        "permissions": [
            {"type": "permission", "resource": "repo", "collection": ["test.grain.photo", "test.grain.gallery"]},
            {"type": "permission", "resource": "repo", "collection": ["test.grain.like"], "action": ["create", "delete"]},
            {"type": "permission", "resource": "repo", "collection": ["app.bsky.feed.post"]},
            {"type": "permission", "resource": "rpc", "inheritAud": true, "lxm": ["test.grain.actor.getProfile", "test.grain.feed.post"]},
            {"type": "permission", "resource": "rpc", "aud": "*", "lxm": ["test.grain.describe"]},
            {"type": "permission", "resource": "rpc", "aud": "did:web:other.test#x", "lxm": ["test.grain.other"]},
            {"type": "permission", "resource": "rpc", "lxm": []},
            {"type": "permission", "resource": "space", "spaceType": "test.grain.space"},
        ],
    })
}

/// A lexicon document of `id`, its main def `main`.
fn lexicon(id: &str, main: Value) -> Value {
    json!({"$type": SCHEMA_COLLECTION, "lexicon": 1, "id": id, "defs": {"main": main}})
}

/// The key the service signs its repo's commits with.
fn signer() -> Keypair {
    Keypair::from_bytes(Curve::K256, &[9; 32]).unwrap()
}

async fn did_json(State(s): State<Arc<Service>>) -> Json<Value> {
    let url = s.url.lock().unwrap().clone();
    let port = url.rsplit(':').next().unwrap().to_string();
    let service =
        |id: &str, at: String| json!({"id": format!("#{id}"), "type": "x", "serviceEndpoint": at});
    let key = signer().public().to_multibase();
    Json(json!({
        "id": SERVICE,
        "verificationMethod": [{"id": format!("{SERVICE}#atproto"), "type": "Multikey", "controller": SERVICE, "publicKeyMultibase": key}],
        "service": [
            service("grain_appview", url.clone()),
            service("atproto_pds", format!("{url}/")),
            service("private", format!("https://127.0.0.1:{port}")),
            service("closed", "http://127.0.0.1:1".into()),
        ],
    }))
}

/// A DNS server on a loopback UDP port answering each TXT question, its
/// name in lower case with no last dot, with the strings of each record
/// `records` gives, or no such name where it gives none. Its address.
async fn dns(records: fn(&str) -> Option<Vec<Vec<&'static str>>>) -> std::net::SocketAddr {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let at = socket.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0u8; 512];
        loop {
            let (n, from) = socket.recv_from(&mut buf).await.unwrap();
            let query = &buf[..n];
            // The question's name, then its type and class.
            let (mut labels, mut end) = (Vec::new(), 12);
            while query[end] != 0 {
                let len = usize::from(query[end]);
                labels.push(String::from_utf8_lossy(&query[end + 1..end + 1 + len]).to_lowercase());
                end += 1 + len;
            }
            let kind = u16::from_be_bytes([query[end + 1], query[end + 2]]);
            end += 5;
            let found = records(&labels.join(".")).filter(|_| kind == 16);
            let rcode = if found.is_some() { 0 } else { 3 };
            let found = found.unwrap_or_default();
            let mut out = query[..2].to_vec();
            out.extend_from_slice(&[0x81, 0x80 | rcode, 0, 1, 0, found.len() as u8, 0, 0, 0, 0]);
            out.extend_from_slice(&query[12..end]);
            for strings in found {
                let data = strings.iter().fold(Vec::new(), |mut d, s| {
                    d.push(s.len() as u8);
                    d.extend_from_slice(s.as_bytes());
                    d
                });
                // The question's name, TXT, IN, a minute.
                out.extend_from_slice(&[0xc0, 0x0c, 0, 16, 0, 1, 0, 0, 0, 60]);
                out.extend_from_slice(&(data.len() as u16).to_be_bytes());
                out.extend_from_slice(&data);
            }
            socket.send_to(&out, from).await.unwrap();
        }
    });
    at
}

/// The `_lexicon` TXT records of the service's lexicons.
fn lexicon_records(name: &str) -> Option<Vec<Vec<&'static str>>> {
    match name {
        "_lexicon.grain.test" => Some(vec![vec!["did=did:web:", "grain.test"], vec!["v=spf1"]]),
        "_lexicon.twice.test" => Some(vec![
            vec!["did=did:web:grain.test"],
            vec!["did=did:web:other.test"],
        ]),
        _ => None,
    }
}

/// The service's repo, where its lexicons are published: each NSID's
/// schema record.
fn schemas() -> BTreeMap<String, Vec<u8>> {
    let photo = json!({"type": "record", "description": "A photo in a gallery"});
    let mut gallery = lexicon(
        "test.grain.gallery",
        json!({"type": "record", "key": "tid"}),
    );
    gallery["description"] = json!("Galleries of photos");
    let records = [
        (SET, lexicon(SET, set())),
        (
            "test.grain.notASet",
            lexicon("test.grain.notASet", json!({"type": "query"})),
        ),
        (
            "test.grain.photo",
            lexicon("test.grain.photo", photo.clone()),
        ),
        ("test.grain.gallery", gallery),
        (
            "test.grain.space",
            lexicon(
                "test.grain.space",
                json!({"type": "space", "key": "any", "title": "Grain album", "collections": ["test.grain.photo", "test.grain.like"]}),
            ),
        ),
        // Published under another's name.
        ("test.grain.comment", lexicon("test.grain.photo", photo)),
    ];
    let encode = |v: &Value| drisl::encode(&drisl::Value::from_json(v).unwrap());
    records
        .iter()
        .map(|(nsid, v)| (nsid.to_string(), encode(v)))
        .collect()
}

/// `com.atproto.sync.getRecord`: the proof of a schema record, or of its
/// absence, from the service's repo.
async fn get_record(Query(q): Query<HashMap<String, String>>) -> Response {
    assert_eq!(
        (q["did"].as_str(), q["collection"].as_str()),
        (SERVICE, SCHEMA_COLLECTION)
    );
    let records = schemas();
    let paths = records
        .iter()
        .map(|(nsid, r)| (format!("{SCHEMA_COLLECTION}/{nsid}"), Cid::of_cbor(r)));
    let tree = Tree::build(&paths.collect());
    let rev = atproto::tid::tid_from(now() * 1_000_000, 1);
    let commit = Commit::sign(SERVICE, tree.root(), &rev, &signer());
    let mut blocks = vec![(commit.cid(), commit.to_bytes())];
    blocks.extend(tree.covering_proof(&format!("{SCHEMA_COLLECTION}/{}", q["rkey"])));
    let record = records.get(&q["rkey"]);
    blocks.extend(record.map(|r| (Cid::of_cbor(r), r.clone())));
    let proof = car::write(
        &[commit.cid()],
        blocks.iter().map(|(c, b)| (c, b.as_slice())),
    );
    ([("content-type", "application/vnd.ipld.car")], proof).into_response()
}

/// A method of the service's: its service auth checked first.
async fn method(
    State(s): State<Arc<Service>>,
    Path(nsid): Path<String>,
    m: Method,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let token = headers["authorization"]
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap();
    let (_, unchecked) = service_auth::parts(token).unwrap();
    let plc = s.plc.lock().unwrap().clone();
    let doc: Value = reqwest::get(format!("{plc}/{}", unchecked.iss))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let key = did::signing_key(&doc).unwrap();
    let claims = service_auth::verify(token, &key, now()).unwrap();
    assert!(
        [SERVICE, APPVIEW].contains(&claims.aud.as_str()),
        "{}",
        claims.aud
    );
    assert_eq!(claims.lxm.as_deref(), Some(nsid.as_str()));
    s.took.lock().unwrap().push(Took {
        method: m.to_string(),
        nsid: nsid.clone(),
        query,
        headers,
        body: body.to_vec(),
        claims,
    });
    match nsid.as_str() {
        "test.grain.fail" => (
            StatusCode::INTERNAL_SERVER_ERROR,
            [("retry-after", "5"), ("content-language", "en")],
            Json(json!({"error": "Boom", "message": "it broke"})),
        )
            .into_response(),
        "test.grain.gone" => (StatusCode::NOT_FOUND, "nope").into_response(),
        "test.grain.teapot" => StatusCode::IM_A_TEAPOT.into_response(),
        _ => (
            [
                ("atproto-repo-rev", "rev1"),
                ("content-language", "en"),
                ("x-other", "no"),
            ],
            Json(json!({"echo": nsid})),
        )
            .into_response(),
    }
}

/// The service, at an address of its own.
async fn service() -> (Arc<Service>, String) {
    let s = Arc::new(Service::default());
    let router = Router::new()
        .route("/.well-known/did.json", routing::get(did_json))
        .route("/xrpc/com.atproto.sync.getRecord", routing::get(get_record))
        .route("/xrpc/{nsid}", routing::get(method).post(method))
        .with_state(s.clone());
    let url = serve(router).await;
    *s.url.lock().unwrap() = url.clone();
    (s, url)
}

/// A host reaching the service as `grain.test`, and the service: at its
/// own address (`reachable`, on http) or as one on https would.
async fn network(reachable: bool) -> (Running, Arc<Service>) {
    let (s, url) = service().await;
    let address = url.strip_prefix("http://").unwrap();
    let hosts = format!("grain.test={address}");
    let dns = dns(lexicon_records).await.to_string();
    let vars = [
        ("DID_WEB_SCHEME", "http"),
        ("DID_WEB_HOSTS", hosts.as_str()),
        ("DNS_SERVERS", dns.as_str()),
    ];
    let h = match reachable {
        true => start_reachable(&vars).await,
        false => start(&vars, false).await,
    };
    *s.plc.lock().unwrap() = plc_url(&h);
    (h, s)
}

async fn put_membership(h: &Running, did: &str, who: &str, roles: &[&str]) {
    let collection = format!("{NS}.membership");
    let value = json!({"$type": collection, "roles": roles, "createdAt": "2026-11-03T00:00:00Z"});
    let space = members_space(did);
    let exists = h
        .host
        .group_record(did, &space, &collection, who)
        .unwrap()
        .is_some();
    let rkey = who.to_string();
    let write = match exists {
        true => Write::Update {
            collection,
            rkey,
            value,
        },
        false => Write::Create {
            collection,
            rkey,
            value,
        },
    };
    h.host.space_write(did, &space, &[write]).await.unwrap();
}

/// Riders, Alice's; Bob a publisher, who may do anything as the group;
/// Carol a photographer, who may post photos as it alone.
async fn group(h: &Running) -> (String, [Authority; 3]) {
    let [alice, bob, carol] = people(h).await;
    let did = start_group(
        h,
        &alice,
        json!({"handle": RIDERS, "displayName": "Riders"}),
    )
    .await;
    for (rkey, permissions) in [
        ("publisher", json!(["repo:*"])),
        ("photographer", json!(["repo:test.grain.photo"])),
    ] {
        let value =
            json!({"$type": format!("{NS}.role"), "displayName": rkey, "permissions": permissions});
        let write = Write::Create {
            collection: format!("{NS}.role"),
            rkey: rkey.into(),
            value,
        };
        h.host
            .space_write(&did, &members_space(&did), &[write])
            .await
            .unwrap();
    }
    put_membership(h, &did, &bob.did, &["member", "publisher"]).await;
    put_membership(h, &did, &carol.did, &["member", "photographer"]).await;
    (did, [alice, bob, carol])
}

/// An app asking for `scope`, signed in as `group` by `member`: it, and
/// its access token.
async fn signed_in(h: &Running, member: &Authority, group: &str, scope: &str) -> (App, String) {
    let app = App::loopback(scope);
    let tokens = app.sign_in(h, member, group).await;
    let token = tokens["access_token"].as_str().unwrap().to_string();
    (app, token)
}

/// `nsid` (with its query) called with `app`'s `token` and `headers`,
/// `body` as JSON (a POST) or none (a GET), once more with the host's
/// nonce if it asks.
async fn call(
    h: &Running,
    app: &App,
    token: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
) -> Said {
    let nsid = target.split('?').next().unwrap();
    let mut said = None;
    for _ in 0..2 {
        let url = format!("{}/xrpc/{target}", h.url);
        let (method, req) = match body {
            Some(b) => ("POST", h.http.post(url).json(b)),
            None => ("GET", h.http.get(url)),
        };
        let mut req = req
            .header("authorization", format!("DPoP {token}"))
            .header("dpop", app.resource_proof(h, method, nsid, token));
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let got = app.said(req).await;
        let stale = got
            .headers
            .get("www-authenticate")
            .is_some_and(|v| v.to_str().unwrap().contains("use_dpop_nonce"));
        said = Some(got);
        if !stale {
            break;
        }
    }
    said.unwrap()
}

/// `target` called with an app password's session.
async fn bearer(h: &Running, token: &str, target: &str, headers: &[(&str, &str)]) -> (u16, Value) {
    let mut req = h
        .http
        .get(format!("{}/xrpc/{target}", h.url))
        .bearer_auth(token);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let res = req.send().await.unwrap();
    (
        res.status().as_u16(),
        res.json().await.unwrap_or(Value::Null),
    )
}

fn to(service: &str) -> [(&'static str, &str); 1] {
    [("atproto-proxy", service)]
}

#[tokio::test]
async fn sends_a_call_on_signed_as_the_group_and_its_answer_back() {
    let (h, s) = network(true).await;
    let (did, [alice, ..]) = group(&h).await;
    let scope = format!("atproto {INCLUDE} blob:image/*");
    let (app, token) = signed_in(&h, &alice, &did, &scope).await;

    // A query, its parameters, and the headers an AppView reads.
    let headers = [
        ("atproto-proxy", APPVIEW),
        ("accept-language", "fr"),
        ("atproto-accept-labelers", "did:plc:labeler"),
        ("x-atproto-thing", "yes"),
        ("x-unrelated", "no"),
        ("content-type", "text/plain"),
    ];
    let said = call(
        &h,
        &app,
        &token,
        "test.grain.actor.getProfile?actor=alice&limit=2",
        &headers,
        None,
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(said.body, json!({"echo": "test.grain.actor.getProfile"}));
    assert_eq!(said.headers["atproto-repo-rev"], "rev1");
    assert_eq!(said.headers["content-language"], "en");
    assert!(said.headers.get("x-other").is_none());
    let took = s.took.lock().unwrap().pop().unwrap();
    assert_eq!(
        (took.method.as_str(), took.nsid.as_str()),
        ("GET", "test.grain.actor.getProfile")
    );
    assert_eq!(took.query["actor"], "alice");
    assert_eq!(took.query["limit"], "2");
    // Signed as the group, for the service's DID alone, and that method.
    assert_eq!(took.claims.iss, did);
    assert_eq!(took.claims.aud, SERVICE);
    assert!(took.claims.exp <= now() + 60);
    assert_eq!(took.headers["accept-language"], "fr");
    assert_eq!(took.headers["atproto-accept-labelers"], "did:plc:labeler");
    assert_eq!(took.headers["x-atproto-thing"], "yes");
    // The encodings the app takes, as it asked.
    assert_eq!(took.headers["accept-encoding"], "gzip");
    assert!(took.headers.get("x-unrelated").is_none());
    assert!(took.headers.get("content-type").is_none());
    assert!(took.headers.get("dpop").is_none());

    // A procedure, its body as sent.
    let body = json!({"text": "hello"});
    let said = call(
        &h,
        &app,
        &token,
        "test.grain.feed.post",
        &to(APPVIEW),
        Some(&body),
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let took = s.took.lock().unwrap().pop().unwrap();
    assert_eq!(took.method, "POST");
    assert_eq!(serde_json::from_slice::<Value>(&took.body).unwrap(), body);
    assert_eq!(took.headers["content-type"], "application/json");

    // A method the set holds for any service.
    let said = call(&h, &app, &token, "test.grain.describe", &to(APPVIEW), None).await;
    assert_eq!(said.status, 200, "{}", said.body);

    // A failure comes back as the service named it, but a 500 as the
    // upstream's failure.
    for (nsid, status, error, message) in [
        ("test.grain.fail", 502, "Boom", "it broke"),
        (
            "test.grain.gone",
            404,
            "XRPCNotSupported",
            "XRPCNotSupported",
        ),
        ("test.grain.teapot", 418, "Unknown", "Unknown"),
    ] {
        let scope = format!("atproto rpc:{nsid}?aud=did:web:grain.test%23grain_appview");
        let (app, token) = signed_in(&h, &alice, &did, &scope).await;
        let said = call(&h, &app, &token, nsid, &to(APPVIEW), None).await;
        assert_eq!(said.error(), (status, error), "{nsid}: {}", said.body);
        assert_eq!(said.body["message"], message);
        if status == 502 {
            assert_eq!(said.headers["retry-after"], "5");
            assert!(said.headers.get("content-language").is_none());
        }
    }
}

#[tokio::test]
async fn reads_another_apps_permission_set_as_it_publishes_it() {
    let (h, _) = network(true).await;
    let (did, [alice, _, carol]) = group(&h).await;
    let set = lexicon(SET, set());
    assert_eq!(
        included(INCLUDE, &set),
        [
            "repo:test.grain.photo",
            "repo:test.grain.gallery",
            "repo:test.grain.like?action=create&action=delete",
            "rpc:test.grain.actor.getProfile?aud=did:web:grain.test%23grain_appview",
            "rpc:test.grain.feed.post?aud=did:web:grain.test%23grain_appview",
            "rpc:test.grain.describe?aud=*",
            "space:test.grain.space",
        ]
    );
    // With no audience to inherit, its methods for a service it names
    // alone.
    let without = included("include:test.grain.authFull", &set);
    assert!(
        without.iter().all(|s| !s.contains("getProfile")),
        "{without:?}"
    );
    assert!(without.contains(&"rpc:test.grain.describe?aud=*".to_string()));

    let asked: Vec<String> = [
        "atproto",
        INCLUDE,
        "include:test.nowhere.authFull",
        "include:test.twice.authFull",
        "include:test.grain.notASet",
        "include:test.grain.missing",
        "include:org.atgrp.authParticipate",
        "include:nodots",
        "blob:image/*",
    ]
    .map(String::from)
    .into();
    let sets = h.host.permission_sets(&asked).await;
    assert_eq!(sets.keys().collect::<Vec<_>>(), [INCLUDE]);
    // Kept, it is not read again.
    assert_eq!(h.host.permission_sets(&asked).await, sets);
    let roles = |r: &[&str]| r.iter().map(|r| r.to_string()).collect::<Vec<_>>();
    // Whoever may do anything as the group keeps it whole.
    let all = h
        .host
        .narrow(&did, &roles(&["admin"]), &asked, &sets)
        .unwrap();
    assert_eq!(all, ["atproto", INCLUDE, "blob:image/*"]);
    let concrete = group_host::oauth_scope::concrete(&all, &did, &sets);
    assert!(
        concrete.contains("rpc:test.grain.feed.post?aud=did:web:grain.test%23grain_appview"),
        "{concrete}"
    );
    // A photographer, what of it they may write.
    let some = h
        .host
        .narrow(&did, &roles(&["member", "photographer"]), &asked, &sets)
        .unwrap();
    assert_eq!(some, ["atproto", "repo:test.grain.photo", "blob:image/*"]);
    let none = h
        .host
        .narrow(&did, &roles(&["member"]), &asked, &sets)
        .unwrap();
    assert_eq!(none, ["atproto"]);

    // The approval page names it in its own words.
    let app = App::loopback(&asked.join(" "));
    let request_uri = app.push(&h, &[]).await;
    let lxm = format!("{INTERNAL}.getAuthorization");
    let (status, view) = get(
        &h,
        &lxm,
        &format!("requestUri={request_uri}"),
        &[auth(&h, &carol, &lxm)],
    )
    .await;
    assert_eq!(status, 200, "{view}");
    let labels = view["labels"].as_array().unwrap();
    assert!(
        labels.contains(
            &json!({"scope": INCLUDE, "title": "Grain test", "text": "Everything Grain does"})
        ),
        "{view}"
    );
    let (status, _) = approve(&h, &alice, &request_uri, &did).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn names_each_type_of_space_asked_for_as_its_lexicon_declares_it() {
    let (h, _) = network(true).await;
    let (_, [alice, ..]) = group(&h).await;
    let scope = [
        "atproto",
        "space:test.grain.space?action=read",
        "space:test.grain.space?action=create&collection=test.grain.photo",
        "space:test.grain.notASet?action=read",
        "space:test.grain.missing?action=read",
        // In the group's place, one scope for each space its roles read.
        "space:*?action=read",
    ];
    let app = App::loopback(&scope.join(" "));
    let request_uri = app.push(&h, &[]).await;
    let lxm = format!("{INTERNAL}.getAuthorization");
    let (status, view) = get(
        &h,
        &lxm,
        &format!("requestUri={request_uri}"),
        &[auth(&h, &alice, &lxm)],
    )
    .await;
    assert_eq!(status, 200, "{view}");
    let spaces = view["spaces"].as_array().unwrap();
    let named: Vec<(&str, &str)> = spaces
        .iter()
        .map(|s| (s["nsid"].as_str().unwrap(), s["title"].as_str().unwrap()))
        .collect();
    // This host's own, as its lexicons have them, and another app's as it
    // publishes it; none for a lexicon that isn't a space's, or isn't
    // published.
    assert_eq!(
        named,
        [
            ("org.atgrp.members", "Group members"),
            ("org.atgrp.meta", "Group info"),
            ("test.grain.space", "Grain album"),
        ],
        "{view}"
    );
    assert_eq!(
        spaces[2]["collections"],
        json!([{"collection": "test.grain.photo"}, {"collection": "test.grain.like"}])
    );
}

#[tokio::test]
async fn says_what_another_apps_records_are_as_their_lexicons_describe_them() {
    let (h, _) = network(true).await;
    let (did, [alice, bob, _]) = group(&h).await;
    let kinds = [
        "test.grain.photo",
        "test.grain.gallery",
        "test.grain.comment",
        "test.grain.like",
        "app.bsky.feed.post",
    ];
    let scope: Vec<String> = kinds.iter().map(|k| format!("repo:{k}")).collect();
    let (app, token) = signed_in(&h, &bob, &did, &format!("atproto {}", scope.join(" "))).await;
    for kind in kinds {
        let record = json!({"$type": kind, "createdAt": "2026-11-26T00:00:00Z"});
        let body = json!({"repo": did, "collection": kind, "rkey": "one", "record": record});
        let said = app
            .call(&h, "com.atproto.repo.createRecord", &token, Some(&body))
            .await;
        assert_eq!(said.status, 200, "{}", said.body);
    }
    let lxm = format!("{INTERNAL}.listGroupTokens");
    let query = format!("group={did}");
    let (status, listed) = get(&h, &lxm, &query, &[auth(&h, &alice, &lxm)]).await;
    assert_eq!(status, 200, "{listed}");
    let described: HashMap<&str, Option<&str>> = listed["activity"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| {
            let write = &a["write"];
            let kind = write["collection"].as_str()?;
            Some((kind, write["description"].as_str()))
        })
        .collect();
    // Its main def's description, or else the lexicon's own; nothing for
    // one published under another's name, one not published, or one whose
    // publisher cannot be found.
    assert_eq!(
        described,
        HashMap::from([
            ("test.grain.photo", Some("A photo in a gallery")),
            ("test.grain.gallery", Some("Galleries of photos")),
            ("test.grain.comment", None),
            ("test.grain.like", None),
            ("app.bsky.feed.post", None),
        ])
    );
    // The app, as the loopback client is named.
    let session = &listed["sessions"][0];
    assert_eq!(
        session["client"],
        json!({"clientId": app.id, "name": "An app on this device"})
    );
}

#[tokio::test]
async fn refuses_a_call_the_scope_does_not_hold() {
    let (h, s) = network(true).await;
    let (did, [alice, ..]) = group(&h).await;
    let scope = "atproto rpc:test.grain.actor.getProfile?aud=did:web:grain.test%23grain_appview";
    let (app, token) = signed_in(&h, &alice, &did, scope).await;
    for (nsid, service) in [
        ("test.grain.feed.post", APPVIEW),
        (
            "test.grain.actor.getProfile",
            "did:web:grain.test#atproto_pds",
        ),
    ] {
        let said = call(&h, &app, &token, nsid, &to(service), None).await;
        assert_eq!(said.error(), (403, "ScopeMissingError"), "{}", said.body);
        let needed = format!("rpc:{nsid}?aud={}", service.replace('#', "%23"));
        assert_eq!(
            said.body["message"],
            format!("Missing required scope \"{needed}\"")
        );
    }
    assert!(s.took.lock().unwrap().is_empty());

    // `transition:generic` holds any method but chat's;
    // `transition:chat.bsky`, chat's.
    let (app, token) = signed_in(&h, &alice, &did, "atproto transition:generic").await;
    let said = call(&h, &app, &token, "test.grain.anything", &to(APPVIEW), None).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let said = call(
        &h,
        &app,
        &token,
        "chat.bsky.convo.listConvos",
        &to(APPVIEW),
        None,
    )
    .await;
    assert_eq!(said.error(), (403, "ScopeMissingError"));
    let (app, token) = signed_in(
        &h,
        &alice,
        &did,
        "atproto transition:generic transition:chat.bsky",
    )
    .await;
    let said = call(
        &h,
        &app,
        &token,
        "chat.bsky.convo.listConvos",
        &to(APPVIEW),
        None,
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);

    // A token for its own spaces calls no other service.
    let (app, token) = signed_in(&h, &alice, &did, "atproto repo:test.grain.photo").await;
    let said = call(&h, &app, &token, "test.grain.anything", &to(APPVIEW), None).await;
    assert_eq!(said.error(), (403, "ScopeMissingError"));
}

#[tokio::test]
async fn stops_once_the_member_could_no_longer_give_it() {
    let (h, _) = network(true).await;
    let (did, [_, bob, _]) = group(&h).await;
    let scope = "atproto transition:generic transition:chat.bsky";
    // A photographer gives no other service's methods.
    let roles = vec!["member".to_string(), "photographer".to_string()];
    let asked: Vec<String> = scope.split(' ').map(String::from).collect();
    let given = h
        .host
        .narrow(&did, &roles, &asked, &Default::default())
        .unwrap();
    assert_eq!(given, ["atproto"]);
    let (app, token) = signed_in(&h, &bob, &did, scope).await;
    let said = call(&h, &app, &token, "test.grain.anything", &to(APPVIEW), None).await;
    assert_eq!(said.status, 200, "{}", said.body);
    put_membership(&h, &did, &bob.did, &["member"]).await;
    let said = call(&h, &app, &token, "test.grain.anything", &to(APPVIEW), None).await;
    assert_eq!(said.error(), (403, "Forbidden"), "{}", said.body);
}

#[tokio::test]
async fn an_app_passwords_session_calls_anything_but_chat_unless_it_may() {
    let (h, s) = network(true).await;
    let (did, [alice, ..]) = group(&h).await;
    for (privileged, chat) in [(false, 400), (true, 200)] {
        let lxm = format!("{INTERNAL}.createAppPassword");
        let body =
            json!({"group": did, "name": format!("p{privileged}"), "privileged": privileged});
        let (status, made) = post(&h, &lxm, &body, &[auth(&h, &alice, &lxm)]).await;
        assert_eq!(status, 200, "{made}");
        let password = made["password"].as_str().unwrap();
        let signed = json!({"identifier": RIDERS, "password": password});
        let (status, session) = post(&h, "com.atproto.server.createSession", &signed, &[]).await;
        assert_eq!(status, 200, "{session}");
        let access = session["accessJwt"].as_str().unwrap();
        let (status, said) = bearer(&h, access, "test.grain.anything?x=1", &to(APPVIEW)).await;
        assert_eq!(status, 200, "{said}");
        assert_eq!(s.took.lock().unwrap().pop().unwrap().claims.iss, did);
        let (status, said) = bearer(&h, access, "chat.bsky.convo.listConvos", &to(APPVIEW)).await;
        assert_eq!(status, chat, "{said}");
        if chat == 400 {
            assert_eq!(said["error"], "InvalidToken");
            assert_eq!(said["message"], "Bad token method");
        }
    }
}

#[tokio::test]
async fn sends_preferences_asked_of_another_appview_on_to_it() {
    let (h, s) = network(true).await;
    let (did, [alice, ..]) = group(&h).await;
    let (app, token) = signed_in(&h, &alice, &did, "atproto transition:generic").await;
    let get = "app.bsky.actor.getPreferences";
    let said = call(&h, &app, &token, get, &to(APPVIEW), None).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(said.body, json!({"echo": get}));
    let put = "app.bsky.actor.putPreferences";
    let body = json!({"preferences": []});
    let said = call(&h, &app, &token, put, &to(APPVIEW), Some(&body)).await;
    assert_eq!(said.body, json!({"echo": put}));
    let took = s.took.lock().unwrap().pop().unwrap();
    assert_eq!(
        (took.method.as_str(), took.claims.iss.as_str()),
        ("POST", did.as_str())
    );
    assert_eq!(serde_json::from_slice::<Value>(&took.body).unwrap(), body);
    // A header naming no service is refused, as for any call.
    let said = call(&h, &app, &token, get, &to(SERVICE), None).await;
    assert_eq!(said.error(), (400, "InvalidRequest"), "{}", said.body);
    assert_eq!(
        said.body["message"],
        "no service id specified in proxy header"
    );
}

#[tokio::test]
async fn refuses_what_it_never_proxies() {
    let (h, _) = network(true).await;
    let (did, [alice, mut bob, _]) = group(&h).await;
    let (app, token) = signed_in(&h, &alice, &did, "atproto transition:generic").await;
    let service_did = h.host.config.service_did.clone();
    let own = format!("{service_did}#atgrp");
    let group_pds = format!("{did}#atproto_pds");
    bob.pds = h.host.config.public_url.clone();
    bob.rotate(&h).await;
    let local_endpoint = format!("{}#atproto_pds", bob.did);
    for (nsid, header, status, error, message) in [
        // Not a method of the host's, nor one sent on: as before.
        (
            "test.grain.anything",
            None,
            501,
            "MethodNotImplemented",
            "Method Not Implemented",
        ),
        (
            "com.atproto.server.updateEmail",
            Some(APPVIEW),
            400,
            "InvalidToken",
            "Bad token method",
        ),
        (
            "com.atproto.admin.getAccountInfo",
            Some(APPVIEW),
            400,
            "InvalidToken",
            "Bad token method",
        ),
        (
            "com.atproto.managedspace.testMethod",
            Some(APPVIEW),
            400,
            "InvalidToken",
            "Bad token method",
        ),
        (
            "test.grain.x",
            Some("did:web:grain.test"),
            400,
            "InvalidRequest",
            "no service id specified in proxy header",
        ),
        (
            "test.grain.x",
            Some("did:web:grain.test#"),
            400,
            "InvalidRequest",
            "no service id specified in proxy header",
        ),
        (
            "test.grain.x",
            Some("#grain_appview"),
            400,
            "InvalidRequest",
            "no did specified in proxy header",
        ),
        (
            "test.grain.x",
            Some("did:web:grain.test#a#b"),
            400,
            "InvalidRequest",
            "invalid proxy header format",
        ),
        (
            "test.grain.x",
            Some("did:web:grain.test #a"),
            400,
            "InvalidRequest",
            "proxy header cannot contain spaces",
        ),
        (
            "test.grain.x",
            Some(&own),
            400,
            "InvalidRequest",
            "a call is never proxied to this host itself",
        ),
        (
            "test.grain.x",
            Some(&group_pds),
            400,
            "InvalidRequest",
            "a call is never proxied to this host itself",
        ),
        (
            "test.grain.x",
            Some(&local_endpoint),
            400,
            "InvalidRequest",
            "a call is never proxied to this host itself",
        ),
        (
            "test.grain.x",
            Some("did:example:nobody#svc"),
            400,
            "InvalidRequest",
            "could not resolve proxy did",
        ),
        (
            "test.grain.x",
            Some("did:web:grain.test#unknown"),
            400,
            "InvalidRequest",
            "could not resolve proxy did service url",
        ),
        (
            "test.grain.x",
            Some("did:web:grain.test#closed"),
            502,
            "UpstreamFailure",
            "Upstream service unreachable",
        ),
    ] {
        let headers: Vec<(&str, &str)> = header.map(|h| ("atproto-proxy", h)).into_iter().collect();
        let said = call(&h, &app, &token, nsid, &headers, None).await;
        assert_eq!(
            said.error(),
            (status, error),
            "{nsid} {header:?}: {}",
            said.body
        );
        assert_eq!(said.body["message"], message, "{header:?}");
    }
    // A header that is no text.
    let mut req = h.http.get(format!("{}/xrpc/test.grain.x", h.url));
    req = req.header(
        "atproto-proxy",
        reqwest::header::HeaderValue::from_bytes(b"did:web:\xffx#y").unwrap(),
    );
    let said = app.said(req).await;
    assert_eq!(said.error(), (400, "InvalidRequest"));
    // With no token, nothing is sent on.
    let (status, said) = get(&h, "test.grain.x", "", &[("atproto-proxy", APPVIEW.into())]).await;
    assert_eq!((status, said["error"].as_str()), (401, Some("AuthMissing")));
    // From a browser, anywhere.
    let res = h
        .http
        .request(
            reqwest::Method::OPTIONS,
            format!("{}/xrpc/test.grain.x", h.url),
        )
        .header(
            "access-control-request-headers",
            "authorization, dpop, atproto-proxy",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 204);
    let allowed = res.headers()["access-control-allow-headers"]
        .to_str()
        .unwrap();
    assert!(allowed.contains("atproto-proxy"), "{allowed}");
}

#[tokio::test]
async fn reaches_a_service_only_at_a_public_address() {
    let (h, _) = network(false).await;
    let (did, [alice, ..]) = group(&h).await;
    let (app, token) = signed_in(&h, &alice, &did, "atproto transition:generic").await;
    for (service, why) in [
        ("did:web:grain.test#private", "is not at a public address"),
        ("did:web:grain.test#grain_appview", "is not on https"),
    ] {
        let said = call(&h, &app, &token, "test.grain.x", &to(service), None).await;
        assert_eq!(said.error(), (502, "UpstreamFailure"), "{}", said.body);
        assert!(
            said.body["message"].as_str().unwrap().contains(why),
            "{}",
            said.body
        );
    }
}

/// What `getServiceAuth` answered `app`'s `token` for `query`.
async fn service_auth(h: &Running, app: &App, token: &str, query: &str) -> Said {
    let target = format!("com.atproto.server.getServiceAuth?{query}");
    call(h, app, token, &target, &[], None).await
}

#[test]
fn reserves_space_and_group_methods() {
    for method in [
        "com.atproto.space.testMethod",
        "com.atproto.managedspace.testMethod",
        "ORG.ATGRP.internal.testMethod",
    ] {
        assert!(group_host::proxy::protected(method), "{method}");
    }
    assert!(!group_host::proxy::protected("test.grain.feed.post"));
}

#[tokio::test]
async fn gives_methodless_service_auth_only_for_an_explicit_service_audience() {
    let (h, s) = network(true).await;
    let (did, [_, bob, _]) = group(&h).await;
    let audience = "did:web:grain.test%23grain_appview";
    let scope = format!("atproto rpc:*?aud={audience}");
    let (app, token) = signed_in(&h, &bob, &did, &scope).await;
    let query = format!("aud={audience}");
    let said = service_auth(&h, &app, &token, &query).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let (_, claims) = service_auth::parts(said.body["token"].as_str().unwrap()).unwrap();
    assert_eq!((claims.aud.as_str(), claims.lxm), (APPVIEW, None));
    assert!((1..=60).contains(&(claims.exp - claims.iat.unwrap())));

    let exp = now() + 30;
    let said = service_auth(&h, &app, &token, &format!("{query}&exp={exp}")).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let (_, claims) = service_auth::parts(said.body["token"].as_str().unwrap()).unwrap();
    assert_eq!(claims.exp, exp);
    let too_long = now() + 90;
    let said = service_auth(&h, &app, &token, &format!("{query}&exp={too_long}")).await;
    assert_eq!(said.error(), (400, "BadExpiration"));

    let said = service_auth(&h, &app, &token, "aud=did:web:grain.test%23other").await;
    assert_eq!(said.error(), (403, "ScopeMissingError"));
    let said = service_auth(&h, &app, &token, "aud=did:web:grain.test").await;
    assert_eq!(said.error(), (400, "InvalidRequest"));

    let lxm = "test.grain.anything";
    let said = call(&h, &app, &token, lxm, &to(APPVIEW), None).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let took = s.took.lock().unwrap().pop().unwrap();
    assert_eq!(took.claims.lxm.as_deref(), Some(lxm));
    let protected = "com.atproto.managedspace.testMethod";
    let said = call(&h, &app, &token, protected, &to(APPVIEW), None).await;
    assert_eq!(said.error(), (400, "InvalidToken"));
    let said = service_auth(&h, &app, &token, &format!("{query}&lxm={protected}")).await;
    assert_eq!(said.error(), (400, "InvalidRequest"));

    put_membership(&h, &did, &bob.did, &["member"]).await;
    let said = service_auth(&h, &app, &token, &query).await;
    assert_eq!(said.error(), (403, "Forbidden"));
}

#[tokio::test]
async fn gives_service_auth_the_service_takes() {
    let (h, s) = network(true).await;
    let (did, [alice, ..]) = group(&h).await;
    let scope = format!("atproto {INCLUDE}");
    let (app, token) = signed_in(&h, &alice, &did, &scope).await;
    let aud = "did:web:grain.test%23grain_appview";
    let exp = now() + 600;
    let said = service_auth(
        &h,
        &app,
        &token,
        &format!("aud={aud}&lxm=test.grain.feed.post&exp={exp}"),
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let jwt = said.body["token"].as_str().unwrap();
    let (_, claims) = service_auth::parts(jwt).unwrap();
    assert_eq!(
        (claims.iss.as_str(), claims.aud.as_str()),
        (did.as_str(), APPVIEW)
    );
    assert_eq!(claims.exp, exp);
    // The service takes it, checked against the group's document.
    let url = format!("{}/xrpc/test.grain.feed.post", s.url.lock().unwrap());
    let res = h.http.post(url).bearer_auth(jwt).send().await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(s.took.lock().unwrap().pop().unwrap().claims.iss, did);

    for (query, status, error, message) in [
        (
            "aud=did:web:grain.test%23grain_appview&lxm=test.grain.other",
            403,
            "ScopeMissingError",
            "Missing required scope \"rpc:test.grain.other?aud=did:web:grain.test%23grain_appview\"",
        ),
        (
            "aud=did:web:grain.test%23grain_appview",
            403,
            "ScopeMissingError",
            "Missing required scope \"rpc:*?aud=did:web:grain.test%23grain_appview\"",
        ),
        (
            "lxm=test.grain.feed.post",
            400,
            "InvalidRequest",
            "Error: Params must have the property \"aud\"",
        ),
    ] {
        let said = service_auth(&h, &app, &token, query).await;
        assert_eq!(said.error(), (status, error), "{query}: {}", said.body);
        assert_eq!(said.body["message"], message);
    }
    // Who calls is checked before what they sent: no aud, asked with a
    // token the host never gave or with none, is refused for the token.
    let said = service_auth(&h, &app, "unknown", "lxm=test.grain.feed.post").await;
    assert_eq!(said.error(), (401, "invalid_token"), "{}", said.body);
    let (status, said) = h
        .get(
            "com.atproto.server.getServiceAuth",
            "lxm=test.grain.feed.post",
        )
        .await;
    assert_eq!((status, said["error"].as_str()), (401, Some("AuthMissing")));

    let (app, token) = signed_in(&h, &alice, &did, "atproto transition:generic").await;
    let now = now();
    let soon = now + 30;
    let ok = service_auth(&h, &app, &token, "aud=did:web:grain.test&lxm=test.grain.x").await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    let (_, claims) = service_auth::parts(ok.body["token"].as_str().unwrap()).unwrap();
    assert_eq!(claims.lxm.as_deref(), Some("test.grain.x"));
    assert!(claims.exp <= now + 61, "{claims:?}");
    let ok = service_auth(
        &h,
        &app,
        &token,
        &format!("aud=did:web:grain.test&lxm=test.grain.x&exp={soon}"),
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    for (query, error, message) in [
        (
            "aud=grain.test&lxm=test.grain.x".to_string(),
            "InvalidRequest",
            "aud must be a valid atproto DID or did#serviceId reference",
        ),
        (
            "aud=did:web:grain.test%23&lxm=test.grain.x".into(),
            "InvalidRequest",
            "aud must be a valid atproto DID or did#serviceId reference",
        ),
        (
            "aud=did:web:grain.test%23a%23b&lxm=test.grain.x".into(),
            "InvalidRequest",
            "aud must be a valid atproto DID or did#serviceId reference",
        ),
        (
            "aud=did:web:grain.test&exp=soon".into(),
            "InvalidRequest",
            "Error: exp must be an integer",
        ),
        (
            format!("aud=did:web:grain.test&lxm=x.y.z&exp={}", now - 10),
            "BadExpiration",
            "expiration is in past",
        ),
        (
            format!("aud=did:web:grain.test&lxm=x.y.z&exp={}", now + 7200),
            "BadExpiration",
            "cannot request a token with an expiration more than an hour in the future",
        ),
        (
            "aud=did:web:grain.test".into(),
            "InvalidRequest",
            "method-less service auth requires a service fragment in aud",
        ),
        (
            "aud=did:web:grain.test&lxm=com.atproto.server.createAppPassword".into(),
            "InvalidRequest",
            "cannot request a service auth token for the following protected method: com.atproto.server.createAppPassword",
        ),
    ] {
        let said = service_auth(&h, &app, &token, &query).await;
        assert_eq!(said.error(), (400, error), "{query}: {}", said.body);
        assert_eq!(said.body["message"], message, "{query}");
    }
    let said = service_auth(&h, &app, &token, "aud=did:web:grain.test%23grain_appview").await;
    assert_eq!(said.error(), (403, "ScopeMissingError"));

    let service_did = &h.host.config.service_did;
    for aud in [
        service_did.clone(),
        format!("{service_did}#atgrp"),
        did.clone(),
        format!("{did}#atproto_pds"),
    ] {
        let target = reqwest::Url::parse_with_params("https://host.test", [("aud", &aud)]).unwrap();
        let query = target.query().unwrap();
        for query in [query.to_string(), format!("{query}&lxm=test.grain.x")] {
            let said = service_auth(&h, &app, &token, &query).await;
            assert_eq!(said.error(), (400, "InvalidRequest"), "{aud}");
            assert_eq!(
                said.body["message"],
                "service auth requires an audience outside this host and group"
            );
        }
    }

    // OAuth and app passwords share the same protected-method boundary.
    let protected = [
        "com.atproto.space.notifyRepoUpdate",
        "com.atproto.space.notifyCredentialsRevoked",
        "com.atproto.managedspace.checkAccess",
        "org.atgrp.internal.migrateReceive",
    ];
    for method in protected {
        let query = format!("aud={SERVICE}&lxm={method}");
        let said = service_auth(&h, &app, &token, &query).await;
        assert_eq!(said.error(), (400, "InvalidRequest"), "{method}");
        assert!(said.body.get("token").is_none());
    }

    // App passwords still work with named external methods, including
    // chat when the password is privileged.
    let lxm = format!("{INTERNAL}.createAppPassword");
    for (privileged, chat_status) in [(false, 400), (true, 200)] {
        let body =
            json!({"group": did, "name": format!("Phone {privileged}"), "privileged": privileged});
        let (_, made) = post(&h, &lxm, &body, &[auth(&h, &alice, &lxm)]).await;
        let signed = json!({"identifier": RIDERS, "password": made["password"]});
        let (_, session) = post(&h, "com.atproto.server.createSession", &signed, &[]).await;
        let access = session["accessJwt"].as_str().unwrap();
        let target = "com.atproto.server.getServiceAuth?aud=did:web:grain.test%23grain_appview";
        let named = format!("{target}&lxm=test.grain.x");
        let (status, said) = bearer(&h, access, &named, &[]).await;
        assert_eq!(status, 200, "{said}");
        let chat = format!("{target}&lxm=chat.bsky.convo.listConvos");
        let (status, said) = bearer(&h, access, &chat, &[]).await;
        assert_eq!(status, chat_status, "{said}");
        if !privileged {
            assert_eq!(said["error"], "InvalidRequest");
            assert_eq!(
                said["message"],
                "insufficient access to request a service auth token for the following method: chat.bsky.convo.listConvos"
            );
        }
        let (status, said) = bearer(&h, access, target, &[]).await;
        assert_eq!(status, 400);
        assert_eq!(said["error"], "InvalidRequest");
        assert_eq!(
            said["message"],
            "method-less service auth requires an OAuth session"
        );

        for method in protected {
            let reserved = format!("{target}&lxm={method}");
            let (status, said) = bearer(&h, access, &reserved, &[]).await;
            assert_eq!(status, 400, "{method}");
            assert_eq!(said["error"], "InvalidRequest");
            assert!(said.get("token").is_none());
        }
    }
}
