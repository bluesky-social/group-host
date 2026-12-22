//! Moving an account here from the console: the host signs in to it at its
//! own server, for the person moving it, and does each step itself.
//! What matters: the account's server is asked only what a move needs; the
//! person moving it stays who they are; each call to it is bound to the
//! host's key, takes the nonce it is asked for, and outlives a token that
//! lapses; and the account, its spaces and its identity arrive as the
//! import methods bring them, after which the tokens are given back.

mod common;

use atproto::mst::Tree;
use atproto::plc::{Op, Service, Signed, tombstone};
use atproto::service_auth::{self, Claims};
use atproto::space::{Commit as SpaceCommit, LtHash, element, star, write_star};
use atproto::{Cid, Commit, Curve, Keypair, car, drisl, jose};
use atproto_client::oauth::{SessionStore, StateStore};
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use common::groups::INTERNAL;
use common::spaces::plc_url;
use common::{Running, serve, start_reachable};
use serde_json::{Value as Json_, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

/// How long to wait between two looks at something under way.
const BRIEFLY: std::time::Duration = std::time::Duration::from_millis(10);
const PHOTO: &[u8] = &[9, 8, 7];
const LOST: &[u8] = b"lost";
const CODE: &str = "plc-code-1";
/// An account there whose document is its own domain's.
const WEB: &str = "did:web:harbor.test";

/// Both the PDS the account and the person moving it live on and its
/// authorization server: it approves at once, for whichever DID a sign-in
/// names, and answers only calls bound to a token it gave and the key it
/// was given for.
#[derive(Default)]
struct Old {
    base: Mutex<String>,
    pushed: Mutex<Vec<HashMap<String, String>>>,
    /// The tokens it gave, and those it takes as lapsed, once each.
    tokens: Mutex<Vec<String>>,
    lapsed: Mutex<Vec<String>>,
    /// How long the first token it gives lasts, in seconds.
    first_lasts: Mutex<i64>,
    revoked: Mutex<Vec<String>>,
    /// The account: its DID, key and rotation key, its last operation,
    /// and its spaces.
    did: Mutex<String>,
    key: Mutex<Option<Keypair>>,
    rotation: Mutex<Option<Keypair>>,
    last: Mutex<Option<Cid>>,
    asked_code: Mutex<u32>,
    calls: Mutex<Vec<String>>,
    /// Whether it says it holds spaces, as the space alpha's servers do;
    /// whether it fails to say anything; and whether its tokens come with
    /// no refresh token.
    spaces: Mutex<bool>,
    undescribed: Mutex<bool>,
    /// Whether it holds back what it says of the lost file and its answer
    /// of the account's repo.
    held: Mutex<bool>,
    no_refresh: Mutex<bool>,
    /// The error it refuses a refresh with, if it does.
    refuse_refresh: Mutex<Option<&'static str>>,
    /// Whether it asks for a DPoP nonce without giving one.
    nonceless: Mutex<bool>,
    /// The account, and its key, it gives the word of instead of the one
    /// asked for.
    speaks_for: Mutex<Option<(String, Keypair)>>,
    /// The move to forget as it refreshes a session: one cancelled
    /// meanwhile.
    ends_move: Mutex<Option<(group_host::store::Store, String)>>,
}

impl Old {
    fn base(&self) -> String {
        self.base.lock().unwrap().clone()
    }
    fn did(&self) -> String {
        self.did.lock().unwrap().clone()
    }
    fn key(&self) -> Keypair {
        self.key.lock().unwrap().clone().unwrap()
    }
    fn forum(&self) -> String {
        format!("at:space/{}/com.example.forum/general", self.did())
    }
    fn empty(&self) -> String {
        format!("at:space/{}/com.example.diary/self", self.did())
    }
}

/// A nonce first, at the token endpoint, as atproto's servers ask.
fn nonce_first(headers: &HeaderMap) -> Option<Response> {
    let proof = headers["dpop"].to_str().unwrap();
    let (_, claims) = jose::parts(proof).unwrap();
    let ask = || {
        let body = Json(json!({"error": "use_dpop_nonce"}));
        (StatusCode::BAD_REQUEST, [("dpop-nonce", "n1")], body).into_response()
    };
    (claims["nonce"] != "n1").then(ask)
}

async fn resource(State(old): State<Arc<Old>>) -> Json<Json_> {
    let base = old.base();
    Json(json!({ "resource": base, "authorization_servers": [base] }))
}

async fn server(State(old): State<Arc<Old>>) -> Json<Json_> {
    let base = old.base();
    Json(common::oauth::server_metadata(&base, &base))
}

async fn par(
    State(old): State<Arc<Old>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if let Some(ask) = nonce_first(&headers) {
        return ask;
    }
    old.pushed.lock().unwrap().push(form);
    let uri = json!({"request_uri": "urn:ietf:params:oauth:request_uri:r1", "expires_in": 60});
    Json(uri).into_response()
}

async fn authorize(State(old): State<Arc<Old>>) -> Redirect {
    let pushed = old.pushed.lock().unwrap().last().cloned().unwrap();
    let mut to = reqwest::Url::parse(&pushed["redirect_uri"]).unwrap();
    to.query_pairs_mut()
        .append_pair("code", &pushed["login_hint"])
        .append_pair("state", &pushed["state"])
        .append_pair("iss", &old.base());
    Redirect::to(to.as_str())
}

async fn token(
    State(old): State<Arc<Old>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if let Some(ask) = nonce_first(&headers) {
        return ask;
    }
    let refusal = *old.refuse_refresh.lock().unwrap();
    if let Some(error) = refusal.filter(|_| form["grant_type"] == "refresh_token") {
        let body = Json(json!({"error": error}));
        return (StatusCode::BAD_REQUEST, body).into_response();
    }
    if form["grant_type"] == "refresh_token"
        && let Some((store, mover)) = old.ends_move.lock().unwrap().take()
    {
        store.forget_move(&mover).unwrap();
    }
    let mut given = old.tokens.lock().unwrap();
    let access = format!("at{}", given.len() + 1);
    given.push(access.clone());
    // The code is the DID the sign-in named; a refresh is the account's.
    let sub = match form["grant_type"].as_str() {
        "refresh_token" => old.did(),
        _ => form["code"].clone(),
    };
    let lasts = std::mem::replace(&mut *old.first_lasts.lock().unwrap(), 3600);
    let mut tokens = json!({"access_token": access, "refresh_token": format!("r{access}"), "token_type": "DPoP", "sub": sub, "scope": "atproto", "expires_in": lasts});
    if *old.no_refresh.lock().unwrap() {
        tokens.as_object_mut().unwrap().remove("refresh_token");
    }
    Json(tokens).into_response()
}

async fn revoke(
    State(old): State<Arc<Old>>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if let Some(ask) = nonce_first(&headers) {
        return ask;
    }
    old.revoked.lock().unwrap().push(form["token"].clone());
    StatusCode::OK.into_response()
}

/// Whether a call is bound to a token this server gave, by the key it was
/// given for: a refusal if not, asking for a nonce first, as atproto's
/// servers do, and taking a lapsed token as lapsed once.
fn bound(old: &Old, headers: &HeaderMap, nsid: &str) -> Option<Response> {
    let nonceless = *old.nonceless.lock().unwrap();
    let refuse = |error: &str| {
        let challenge = format!("DPoP error=\"{error}\"");
        let headers = [("www-authenticate", challenge), ("dpop-nonce", "n2".into())];
        let mut res = (
            StatusCode::UNAUTHORIZED,
            headers,
            Json(json!({"error": error})),
        )
            .into_response();
        if nonceless {
            res.headers_mut().remove("dpop-nonce");
        }
        Some(res)
    };
    let auth = headers["authorization"].to_str().unwrap();
    let access = auth.strip_prefix("DPoP ").unwrap();
    let (_, claims) = jose::parts(headers["dpop"].to_str().unwrap()).unwrap();
    assert_eq!(claims["ath"], jose::sha256(access));
    assert!(
        claims["htu"]
            .as_str()
            .unwrap()
            .ends_with(&format!("/xrpc/{nsid}"))
    );
    if claims["nonce"] != "n2" {
        return refuse("use_dpop_nonce");
    }
    let mut lapsed = old.lapsed.lock().unwrap();
    if let Some(at) = lapsed.iter().position(|t| t == access) {
        lapsed.remove(at);
        return refuse("invalid_token");
    }
    let given = old.tokens.lock().unwrap().contains(&access.to_string());
    let revoked = old.revoked.lock().unwrap().contains(&access.to_string());
    old.calls.lock().unwrap().push(nsid.into());
    (!given || revoked).then(|| StatusCode::FORBIDDEN.into_response())
}

/// A record's DRISL, from its JSON.
fn encoded(value: Json_) -> Vec<u8> {
    drisl::encode(&drisl::Value::from_json(&value).unwrap())
}

/// `did`'s public repo, signed with `key`, of one post.
fn public_repo(did: &str, key: &Keypair) -> Vec<u8> {
    let post = encoded(
        json!({"$type": "app.bsky.feed.post", "text": "hello", "createdAt": "2026-11-01T00:00:00Z"}),
    );
    let paths = BTreeMap::from([(
        "app.bsky.feed.post/3lzpost".to_string(),
        Cid::of_cbor(&post),
    )]);
    let tree = Tree::build(&paths);
    let commit = Commit::sign(did, tree.root(), "3l5mz5mkbn22b", key);
    let mut blocks: Vec<(Cid, Vec<u8>)> = tree.blocks().into_iter().collect();
    blocks.push((Cid::of_cbor(&post), post));
    blocks.push((commit.cid(), commit.to_bytes()));
    car::write(
        &[commit.cid()],
        blocks.iter().map(|(c, b)| (c, b.as_slice())),
    )
}

/// The forum's meta archive: a memberspace anyone reads.
fn forum_meta(space: &str) -> Vec<u8> {
    let value = |j: Json_| encoded(j);
    let meta =
        drisl::Value::from_json(&json!({"$type": "atproto-space-meta", "ver": 1, "space": space}));
    let drisl::Value::Map(meta) = meta.unwrap() else {
        panic!("a map")
    };
    let policy = value(json!({"$type": "com.atproto.memberspace.policy", "publicRead": true}));
    write_star(&meta, [(&b"policy"[..], &policy[..])])
}

/// `did`'s repo in `space`, of a note holding the photo.
fn space_repo(did: &str, space: &str) -> Vec<u8> {
    let photo = Cid::of_raw(PHOTO).to_string();
    let note = encoded(
        json!({"$type": "com.example.note", "text": "the harbor", "image": {"$type": "blob", "ref": {"$link": photo}, "mimeType": "image/png", "size": 3}, "createdAt": "2026-11-01T00:00:00Z"}),
    );
    // And one that is no record, which the host keeps no copy of.
    let records = BTreeMap::from([
        ("com.example.note/1".to_string(), note),
        (
            "com.example.note/2".to_string(),
            encoded(json!("no record")),
        ),
    ]);
    let mut hash = LtHash::default();
    for (path, value) in &records {
        let (collection, rkey) = path.split_once('/').unwrap();
        hash.add(&element(collection, rkey, &Cid::of_cbor(value)));
    }
    let commit = SpaceCommit {
        repo: did.into(),
        space: space.into(),
        rev: "3lzaaaaaaaaad".into(),
        data: hash.digest(),
    };
    star(&commit, &records)
}

/// The account's server's own methods, each bound to its tokens.
async fn xrpc(
    State(old): State<Arc<Old>>,
    axum::extract::Path(nsid): axum::extract::Path<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // What anyone may read: the account's public repo, its files, and who
    // its handle names.
    match nsid.as_str() {
        "com.atproto.sync.getRepo" => {
            while *old.held.lock().unwrap() {
                tokio::time::sleep(BRIEFLY).await;
            }
            return public_repo(&old.did(), &old.key()).into_response();
        }
        // Two files: the photo, and one that was lost there, which it says
        // only once nothing holds it back.
        "com.atproto.sync.listBlobs" => {
            let files = [PHOTO, LOST].map(|f| Cid::of_raw(f).to_string());
            return Json(json!({ "cids": files })).into_response();
        }
        "com.atproto.sync.getBlob" => {
            if q["cid"] == Cid::of_raw(PHOTO).to_string() {
                return PHOTO.into_response();
            }
            while *old.held.lock().unwrap() {
                tokio::time::sleep(BRIEFLY).await;
            }
            return StatusCode::NOT_FOUND.into_response();
        }
        "com.atproto.server.describeServer" => {
            if *old.undescribed.lock().unwrap() {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let spaces = *old.spaces.lock().unwrap();
            return Json(json!({"availableUserDomains": [".old.test"], "spacesAlpha": spaces}))
                .into_response();
        }
        "com.atproto.identity.resolveHandle" => return StatusCode::BAD_REQUEST.into_response(),
        _ => {}
    }
    if let Some(refused) = bound(&old, &headers, &nsid) {
        return refused;
    }
    let did = old.did();
    let octets =
        |bytes: Vec<u8>, kind: &str| ([("content-type", kind.to_string())], bytes).into_response();
    match nsid.as_str() {
        "com.atproto.server.getServiceAuth" => {
            assert_eq!(q["lxm"], "com.atproto.server.createAccount");
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
            let other = old.speaks_for.lock().unwrap().clone();
            let (iss, key) = other.unwrap_or_else(|| (did, old.key()));
            let claims = Claims::new(&iss, &q["aud"], Some(&q["lxm"]), now, 60);
            Json(json!({"token": service_auth::sign(&key, &claims)})).into_response()
        }
        // Two pages: the forum and an empty space of its own, then the
        // calendar of someone else's it writes in, and one that is no
        // space, left behind.
        "com.atproto.space.listSpaces" => Json(match q.get("cursor") {
            None => json!({"spaces": [{"space": old.forum()}, {"space": old.empty()}], "cursor": "p2"}),
            Some(_) => json!({"spaces": [{"space": "at:space/did:plc:elsewhere/com.example.calendar/main"}, {"space": "no space"}]}),
        })
        .into_response(),
        "com.atproto.space.exportSpaceMeta" => {
            let space = &q["space"];
            let meta = match *space == old.forum() {
                true => forum_meta(space),
                false => {
                    let personal = json!({"$type": "atproto-space-meta", "ver": 1, "space": space});
                    let drisl::Value::Map(m) = drisl::Value::from_json(&personal).unwrap() else {
                        panic!("a map")
                    };
                    let policy = encoded(json!({"$type": "com.atproto.personalspace.policy"}));
                    write_star(&m, [(&b"policy"[..], &policy[..])])
                }
            };
            octets(meta, "application/vnd.dasl.star")
        }
        // The forum's photo, and a CID that is none, left behind.
        "com.atproto.space.listBlobs" => Json(match q["space"] == old.forum() {
            true => json!({"cids": [Cid::of_raw(PHOTO).to_string(), "no CID"]}),
            false => json!({"cids": []}),
        })
        .into_response(),
        "com.atproto.space.getBlob" => octets(PHOTO.to_vec(), "image/png"),
        "com.atproto.space.getRepo" => match q["space"] == old.empty() {
            true => (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "RepoNotFound", "message": "no repo there"})),
            )
                .into_response(),
            false => octets(space_repo(&did, &q["space"]), "application/vnd.dasl.star"),
        },
        "com.atproto.identity.requestPlcOperationSignature" => {
            assert!(body.is_empty(), "a body sent where none is taken");
            *old.asked_code.lock().unwrap() += 1;
            Json(json!({})).into_response()
        }
        "com.atproto.identity.getRecommendedDidCredentials" => {
            if *old.undescribed.lock().unwrap() {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let own = old.rotation.lock().unwrap().clone().unwrap();
            Json(json!({"rotationKeys": [own.public().did_key()]})).into_response()
        }
        "com.atproto.identity.signPlcOperation" => {
            let asked: Json_ = serde_json::from_slice(&body).unwrap();
            if asked["token"] != CODE {
                let no = json!({"error": "InvalidToken", "message": "that is not the code we sent"});
                return (StatusCode::BAD_REQUEST, Json(no)).into_response();
            }
            let strings = |v: &Json_| -> Vec<String> {
                v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
            };
            let op = Op {
                rotation_keys: strings(&asked["rotationKeys"]),
                verification_methods: asked["verificationMethods"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                    .collect(),
                also_known_as: strings(&asked["alsoKnownAs"]),
                services: BTreeMap::from([(
                    "atproto_pds".to_string(),
                    Service {
                        kind: "AtprotoPersonalDataServer".into(),
                        endpoint: asked["services"]["atproto_pds"]["endpoint"].as_str().unwrap().into(),
                    },
                )]),
            };
            let last = *old.last.lock().unwrap();
            let rotation = old.rotation.lock().unwrap().clone().unwrap();
            Json(json!({"operation": op.sign(last, &rotation).to_json()})).into_response()
        }
        other => panic!("no method {other} here"),
    }
}

/// A DID at the old server, made at the test directory: its DID, keys,
/// and its genesis.
async fn plc_account(h: &Running, old: &str, handle: &str) -> (String, Keypair, Keypair, Cid) {
    let key = Keypair::generate(Curve::K256);
    let rotation = Keypair::generate(Curve::K256);
    let op = Op::atproto(
        &key.public().did_key(),
        &[rotation.public().did_key()],
        handle,
        old,
    );
    let genesis = op.sign(None, &rotation);
    let did = genesis.did();
    let res = h
        .http
        .post(format!("{}/{did}", plc_url(h)))
        .json(&genesis.to_json())
        .send()
        .await
        .unwrap();
    assert!(res.status().is_success());
    (did, key, rotation, genesis.cid())
}

/// A host, the old server, the account on it, and the person moving it,
/// signed in to the console: their DID and cookie.
struct World {
    h: Running,
    old: Arc<Old>,
    did: String,
    person: String,
    cookie: String,
}

fn browser() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

fn set_cookie(res: &reqwest::Response, name: &str) -> Option<String> {
    res.headers()
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|c| c.starts_with(&format!("{name}=")))
        .map(|c| c.split(';').next().unwrap().to_string())
}

fn location(res: &reqwest::Response) -> String {
    res.headers()["location"].to_str().unwrap().to_string()
}

/// Goes through a sign-in started at `path` for `who`, with `cookie`: the
/// last answer.
async fn through(h: &Running, path: &str, who: &str, cookie: Option<&str>) -> reqwest::Response {
    let b = browser();
    let url = reqwest::Url::parse_with_params(
        &format!("{}{path}", h.url),
        &[("handle", who), ("back", "/move")],
    )
    .unwrap();
    let mut req = b.get(url);
    if let Some(c) = cookie {
        req = req.header("cookie", c);
    }
    let started = req.send().await.unwrap();
    if started.status() != 303 {
        return started;
    }
    let login = set_cookie(&started, "group_host_login").unwrap();
    let approved = b.get(location(&started)).send().await.unwrap();
    let cookies = [Some(login), cookie.map(String::from)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    b.get(location(&approved))
        .header("cookie", cookies.join("; "))
        .send()
        .await
        .unwrap()
}

/// The document of the account there that is a did:web.
async fn web_document(State(old): State<Arc<Old>>) -> Json<Json_> {
    let pds = json!({"id": "#atproto_pds", "type": "AtprotoPersonalDataServer", "serviceEndpoint": old.base()});
    Json(json!({"id": WEB, "service": [pds]}))
}

async fn world() -> World {
    let old = Arc::new(Old::default());
    *old.first_lasts.lock().unwrap() = 3600;
    *old.spaces.lock().unwrap() = true;
    let router = Router::new()
        .route("/.well-known/did.json", get(web_document))
        .route("/.well-known/oauth-protected-resource", get(resource))
        .route("/.well-known/oauth-authorization-server", get(server))
        .route("/par", post(par))
        .route("/authorize", get(authorize))
        .route("/token", post(token))
        .route("/revoke", post(revoke))
        .route("/xrpc/{nsid}", get(xrpc).post(xrpc))
        .with_state(old.clone());
    let url = serve(router).await;
    *old.base.lock().unwrap() = url.clone();
    let hosts = format!("harbor.test={}", url.strip_prefix("http://").unwrap());
    let vars = [
        ("HANDLE_RESOLVERS", url.as_str()),
        ("DID_WEB_SCHEME", "http"),
        ("DID_WEB_HOSTS", &hosts),
    ];
    let h = start_reachable(&vars).await;
    let (did, key, rotation, last) = plc_account(&h, &url, "harbor.old.test").await;
    *old.did.lock().unwrap() = did.clone();
    *old.key.lock().unwrap() = Some(key);
    *old.rotation.lock().unwrap() = Some(rotation);
    *old.last.lock().unwrap() = Some(last);
    let (person, ..) = plc_account(&h, &url, "dana.old.test").await;
    let signed = through(&h, "/console/login", &person, None).await;
    let cookie = set_cookie(&signed, "group_host_session").unwrap();
    World {
        h,
        old,
        did,
        person,
        cookie,
    }
}

impl World {
    async fn call(&self, nsid: &str, body: Option<Json_>) -> (u16, Json_) {
        let url = format!("{}/xrpc/{INTERNAL}.{nsid}", self.h.url);
        let req = match body {
            Some(b) => self.h.http.post(url).json(&b),
            None => self.h.http.get(url),
        };
        let res = req.header("cookie", &self.cookie).send().await.unwrap();
        (res.status().as_u16(), res.json().await.unwrap_or_default())
    }

    /// `cancelAccountMove`, which takes no input, posted with no body.
    async fn cancel(&self) -> (u16, Json_) {
        let url = format!("{}/xrpc/{INTERNAL}.cancelAccountMove", self.h.url);
        let req = self.h.http.post(url).header("cookie", &self.cookie);
        let res = req.send().await.unwrap();
        (res.status().as_u16(), res.json().await.unwrap_or_default())
    }

    async fn sign_in_to_move(&self) -> reqwest::Response {
        through(
            &self.h,
            "/console/move/login",
            &self.did,
            Some(&self.cookie),
        )
        .await
    }

    /// What `getAccountMove` says once it is as `told`.
    async fn until(&self, told: impl Fn(&Json_) -> bool) -> Json_ {
        loop {
            let (status, moving) = self.call("getAccountMove", None).await;
            assert_eq!(status, 200, "{moving}");
            if told(&moving) {
                return moving;
            }
            tokio::time::sleep(BRIEFLY).await;
        }
    }

    /// `startAccountMove` with `input`: its status, and what
    /// `getAccountMove` says once its copy ends.
    async fn copied(&self, input: Json_) -> (u16, Json_) {
        let (status, _) = self.call("startAccountMove", Some(input)).await;
        let ended = self.until(|moving| moving.get("copying").is_none()).await;
        (status, ended)
    }
}

fn error(said: &(u16, Json_)) -> (u16, &str) {
    (said.0, said.1["error"].as_str().unwrap_or_default())
}

#[tokio::test]
async fn moves_an_account_signed_in_at_its_server_and_gives_its_tokens_back() {
    let w = world().await;
    // Nothing signed in to move yet.
    assert_eq!(w.call("getAccountMove", None).await, (200, json!({})));
    assert_eq!(
        error(&w.call("startAccountMove", Some(json!({}))).await),
        (400, "NotFound")
    );

    // Its server is asked for what a move needs, and the browser comes
    // back still signed in as the person moving it.
    let back = w.sign_in_to_move().await;
    assert_eq!(back.status(), 303);
    assert_eq!(location(&back), "/move");
    assert!(set_cookie(&back, "group_host_session").is_none());
    let asked = w.old.pushed.lock().unwrap().last().cloned().unwrap();
    let service = &w.h.host.config.service_did;
    // Percent-encoded whole: a did:web's port, already %3A, again.
    let aud = service.replace('%', "%25").replace(':', "%3A");
    assert_eq!(
        asked["scope"],
        format!(
            "atproto rpc:com.atproto.server.createAccount?aud={aud}%23atgrp identity:* space:*?authority=*&action=read_self"
        )
    );
    let (status, moving) = w.call("getAccountMove", None).await;
    assert_eq!(status, 200, "{moving}");
    assert_eq!(moving["did"], w.did.as_str());
    assert_eq!(moving["handle"], "harbor.old.test");
    assert_eq!(moving["pds"], w.old.base().as_str());
    assert_eq!(moving["started"], false);
    // Signed in again, the tokens before are given back.
    w.sign_in_to_move().await;
    // (Its own sign-in gave back the person's first, its grant by its
    // refresh token, rat1.)
    assert_eq!(*w.old.revoked.lock().unwrap(), ["rat1", "rat2"]);

    // Started: the account copied, its spaces brought, and a code asked
    // for; the token lapses partway and is refreshed.
    w.old.lapsed.lock().unwrap().push("at3".into());
    let (status, moving) = w.copied(json!({"address": "harbor-club"})).await;
    assert_eq!((status, &moving["started"]), (200, &json!(true)));
    assert_eq!(*w.old.asked_code.lock().unwrap(), 1);
    let host = &w.h.host;
    assert!(
        host.store
            .space(&w.old.forum())
            .unwrap()
            .unwrap()
            .public_read
    );
    assert!(host.store.space(&w.old.empty()).unwrap().is_some());
    let calendar = "at:space/did:plc:elsewhere/com.example.calendar/main";
    assert_eq!(host.store.space_paths(&w.did, calendar).unwrap().len(), 1);

    // The wrong code is its server's to refuse; the right one finishes it.
    let wrong = w
        .call("finishAccountMove", Some(json!({"code": "guess"})))
        .await;
    assert_eq!(error(&wrong), (502, "UpstreamFailure"));
    assert!(
        wrong.1["message"]
            .as_str()
            .unwrap()
            .contains("not the code we sent"),
        "{}",
        wrong.1
    );
    let (status, done) = w
        .call(
            "finishAccountMove",
            Some(json!({"code": format!(" {CODE} ")})),
        )
        .await;
    assert_eq!(status, 200, "{done}");
    assert_eq!(done["handle"], "harbor-club.groups.test");
    assert!(host.deactivation(&w.did).unwrap().is_none());
    assert!(
        host.roles(&w.did, &w.person)
            .unwrap()
            .contains(&"admin".to_string())
    );
    let revoked = w.old.revoked.lock().unwrap().clone();
    assert!(revoked.ends_with(&["rat4".to_string()]), "{revoked:?}");
    assert_eq!(w.call("getAccountMove", None).await, (200, json!({})));
}

#[tokio::test]
async fn refreshes_a_token_about_to_lapse_and_says_what_its_server_refused() {
    let w = world().await;
    // A first token that lasts less than the host waits for: refreshed
    // before its first call. And a server without spaces, as most are
    // yet: it has none to bring.
    *w.old.first_lasts.lock().unwrap() = 10;
    *w.old.spaces.lock().unwrap() = false;
    w.sign_in_to_move().await;
    let (status, moving) = w.copied(json!({})).await;
    assert_eq!((status, &moving["started"]), (200, &json!(true)));
    assert_eq!(
        w.old.tokens.lock().unwrap().len(),
        3,
        "the person's, the account's, and its refresh"
    );
    let calls = w.old.calls.lock().unwrap().clone();
    assert!(
        !calls.iter().any(|c| c.starts_with("com.atproto.space.")),
        "{calls:?}"
    );
    // Cancelling takes no input: a body is refused, as a reference server
    // refuses one.
    let bodied = w.call("cancelAccountMove", Some(json!({}))).await;
    assert_eq!(error(&bodied), (400, "InvalidRequest"));
    assert_eq!(w.cancel().await.0, 200);
    assert!(
        w.h.host.store.account(&w.did).unwrap().is_none(),
        "the copy is discarded"
    );
    // Finishing before starting, or with nothing signed in, is refused.
    assert_eq!(
        error(
            &w.call("finishAccountMove", Some(json!({"code": CODE})))
                .await
        ),
        (400, "NotFound")
    );
    assert_eq!(error(&w.cancel().await), (400, "NotFound"));
    w.sign_in_to_move().await;
    assert_eq!(
        error(
            &w.call("finishAccountMove", Some(json!({"code": CODE})))
                .await
        ),
        (400, "NotStarted")
    );
    // Its server out of reach, the move says so.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let store = &w.h.host.store;
    let mut kept = store.move_of(&w.person, now).unwrap().unwrap();
    let nothing = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    kept.pds = format!("http://{}", nothing.local_addr().unwrap());
    drop(nothing);
    store.stores().sessions().put(&kept.did, &kept).unwrap();
    let unreachable = w.call("startAccountMove", Some(json!({}))).await;
    assert_eq!(error(&unreachable), (502, "UpstreamFailure"));
    // Forgotten before it started, it leaves nothing to discard.
    assert_eq!(w.cancel().await.0, 200);
}

#[tokio::test]
async fn signs_in_to_move_only_for_someone_signed_in_to_the_console() {
    let w = world().await;
    let res = through(&w.h, "/console/move/login", &w.did, None).await;
    assert_eq!(res.status(), 401);
    assert!(
        res.text()
            .await
            .unwrap()
            .contains("sign in to the console first")
    );
    // Signed in, but naming no account to move.
    let res = through(&w.h, "/console/move/login", " ", Some(&w.cookie)).await;
    assert_eq!(res.status(), 400);
    assert!(res.text().await.unwrap().contains("say who you are"));
    // Signed out between starting and coming back, it is refused.
    let b = browser();
    let url = reqwest::Url::parse_with_params(
        &format!("{}/console/move/login", w.h.url),
        &[("handle", w.did.as_str())],
    )
    .unwrap();
    let started = b.get(url).header("cookie", &w.cookie).send().await.unwrap();
    let login = set_cookie(&started, "group_host_login").unwrap();
    let approved = b.get(location(&started)).send().await.unwrap();
    let back = b
        .get(location(&approved))
        .header("cookie", login)
        .send()
        .await
        .unwrap();
    assert_eq!(back.status(), 403);
    assert!(
        back.text()
            .await
            .unwrap()
            .contains("sign in to the console again first")
    );
    assert_eq!(w.call("getAccountMove", None).await, (200, json!({})));

    // An account whose document names no handle is shown by its DID
    // alone: no handle to show.
    let rotation = w.old.rotation.lock().unwrap().clone().unwrap();
    let mut op = Op::atproto(
        &w.old.key().public().did_key(),
        &[rotation.public().did_key()],
        "unnamed",
        &w.old.base(),
    );
    op.also_known_as.clear();
    let last = *w.old.last.lock().unwrap();
    let op = op.sign(last, &rotation);
    let renamed =
        w.h.http
            .post(format!("{}/{}", plc_url(&w.h), w.did))
            .json(&op.to_json())
            .send()
            .await
            .unwrap();
    assert!(renamed.status().is_success());
    w.sign_in_to_move().await;
    let (status, moving) = w.call("getAccountMove", None).await;
    assert_eq!(status, 200, "{moving}");
    assert_eq!(moving["did"], w.did.as_str());
    assert_eq!(moving["pds"], w.old.base().as_str());
    assert_eq!(moving.get("handle"), None, "{moving}");
    // Nor has one ended any keys to keep.
    let end = tombstone(op.cid(), &rotation);
    w.h.host.plc.publish(&w.did, &end).await.unwrap();
    let (status, moving) = w.call("getAccountMove", None).await;
    assert_eq!((status, &moving["otherKeys"]), (200, &json!([])));
}

#[tokio::test]
async fn keeps_the_rotation_keys_the_one_moving_it_keeps() {
    let w = world().await;
    // Two keys its owner added, ahead of its server's own.
    let key = |curve| Keypair::generate(curve).public().did_key();
    let (phone, safe) = (key(Curve::K256), key(Curve::P256));
    let server = w.old.rotation.lock().unwrap().clone().unwrap();
    let own = server.public().did_key();
    let Signed::Update { mut op, .. } = w.h.host.plc.last_op(&w.did).await.unwrap() else {
        panic!("ended")
    };
    op.rotation_keys = vec![phone.clone(), safe.clone(), own.clone()];
    let last = *w.old.last.lock().unwrap();
    let added = op.sign(last, &server);
    w.h.host.plc.publish(&w.did, &added).await.unwrap();
    *w.old.last.lock().unwrap() = Some(added.cid());
    w.sign_in_to_move().await;

    // Its server says which is its own: the others are to keep.
    let (_, moving) = w.call("getAccountMove", None).await;
    let theirs = json!([{"key": phone, "keep": true}, {"key": safe, "keep": true}]);
    assert_eq!(moving["otherKeys"], theirs);
    // Not saying, any may be its own: all are shown, none suggested.
    *w.old.undescribed.lock().unwrap() = true;
    let (_, moving) = w.call("getAccountMove", None).await;
    let any = json!([{"key": phone, "keep": false}, {"key": safe, "keep": false}, {"key": own, "keep": false}]);
    assert_eq!(moving["otherKeys"], any);
    *w.old.undescribed.lock().unwrap() = false;

    // A key not on it is none to keep.
    let keep = |k: &str| Some(json!({"keepKeys": [{"key": k}]}));
    let said = w.call("startAccountMove", keep(&key(Curve::K256))).await;
    assert_eq!(error(&said), (400, "UnknownKey"));
    assert!(w.h.host.store.account(&w.did).unwrap().is_none());
    // The one kept stays, ahead of this host's; its server's own and the
    // one not kept go.
    let (status, moving) = w.copied(json!({"keepKeys": [{"key": safe}]})).await;
    assert_eq!((status, &moving["started"]), (200, &json!(true)));
    assert_eq!(moving.get("otherKeys"), None, "{moving}");
    let code = Some(json!({ "code": CODE }));
    let said = w.call("finishAccountMove", code).await;
    assert_eq!(said.0, 200, "{}", said.1);
    let ours = w.h.host.secrets.rotation.public().did_key();
    let Signed::Update { op, .. } = w.h.host.plc.last_op(&w.did).await.unwrap() else {
        panic!("ended")
    };
    assert_eq!(op.rotation_keys, [safe, ours]);
}

#[tokio::test]
async fn copies_on_its_own_and_says_how_far_until_it_is_cancelled() {
    let w = world().await;
    w.sign_in_to_move().await;
    *w.old.held.lock().unwrap() = true;
    let start = || w.call("startAccountMove", Some(json!({})));
    // It answers with the copy under way, its second file not come yet.
    assert_eq!(start().await.0, 200);
    let half = json!({"step": "files", "done": 1, "of": 2});
    let moving = w.until(|moving| moving["copying"] == half).await;
    assert_eq!(moving["started"], false);
    assert_eq!(moving["handle"], "harbor.old.test");
    assert_eq!(moving.get("otherKeys"), None, "{moving}");
    // One copy of it at a time.
    assert_eq!(error(&start().await), (400, "Copying"));
    // Cancelled, it stops, and nothing of it is kept.
    assert_eq!(w.cancel().await.0, 200);
    assert!(w.h.host.store.account(&w.did).unwrap().is_none());
    // Started again, it is copied whole.
    *w.old.held.lock().unwrap() = false;
    w.sign_in_to_move().await;
    let (status, moving) = w.copied(json!({})).await;
    assert_eq!((status, &moving["started"]), (200, &json!(true)));
}

#[tokio::test]
async fn leaves_someone_elses_move_of_the_account_alone() {
    let mut w = world().await;
    w.sign_in_to_move().await;
    let (_, moving) = w.copied(json!({})).await;
    assert_eq!(moving["started"], true);
    // Another person signs in to the same account to move it.
    let (other, ..) = plc_account(&w.h, &w.old.base(), "erin.old.test").await;
    let signed = through(&w.h, "/console/login", &other, None).await;
    w.cookie = set_cookie(&signed, "group_host_session").unwrap();
    w.sign_in_to_move().await;
    let start = w.call("startAccountMove", Some(json!({}))).await;
    assert_eq!(error(&start), (400, "AlreadyHere"));
    // Cancelling theirs keeps the copy the first one made.
    assert_eq!(w.cancel().await.0, 200);
    let store = &w.h.host.store;
    assert!(store.account(&w.did).unwrap().is_some());
    let pending = store.pending_import(&w.did).unwrap().unwrap();
    assert_eq!((pending.founder, pending.copied), (w.person, true));
}

#[tokio::test]
async fn refuses_a_token_for_another_account_than_the_one_signed_in_to() {
    let w = world().await;
    w.sign_in_to_move().await;
    // Its server answers with the word of another account it holds.
    let (other, key, ..) = plc_account(&w.h, &w.old.base(), "quay.old.test").await;
    *w.old.speaks_for.lock().unwrap() = Some((other.clone(), key));
    let said = w.call("startAccountMove", Some(json!({}))).await;
    assert_eq!(error(&said), (502, "UpstreamFailure"), "{}", said.1);
    let store = &w.h.host.store;
    assert!(store.account(&other).unwrap().is_none());
    assert!(store.account(&w.did).unwrap().is_none());
    // Nothing is held by it: with its own word, it moves.
    *w.old.speaks_for.lock().unwrap() = None;
    let (status, moving) = w.copied(json!({})).await;
    assert_eq!((status, &moving["started"]), (200, &json!(true)));
}

#[tokio::test]
async fn an_account_that_can_never_move_here_is_not_signed_in_to() {
    let w = world().await;
    let back = through(&w.h, "/console/move/login", WEB, Some(&w.cookie)).await;
    assert_eq!(back.status(), 400);
    let said = back.text().await.unwrap();
    assert!(
        said.contains("only a did:plc account can move here"),
        "{said}"
    );
    assert_eq!(w.call("getAccountMove", None).await, (200, json!({})));
}

#[tokio::test]
async fn a_copy_cut_short_is_said_and_one_its_caller_waits_on_is_left_alone() {
    let w = world().await;
    w.sign_in_to_move().await;
    *w.old.held.lock().unwrap() = true;
    // Copied by importAccount, as the command does: as long as it is asked.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let lxm = "com.atproto.server.createAccount";
    let aud = &w.h.host.config.service_did;
    let claims = Claims::new(&w.did, aud, Some(lxm), now.unwrap().as_secs(), 60);
    let jwt = service_auth::sign(&w.old.key(), &claims);
    let import = w.call("importAccount", Some(json!({ "serviceJwt": jwt })));
    let meanwhile = async {
        w.until(|moving| moving.get("copying").is_some()).await;
        assert_eq!(error(&w.cancel().await), (400, "Copying"));
    };
    tokio::select! {
        said = import => panic!("copied without its repo: {said:?}"),
        () = meanwhile => {}
    }
    // Its caller gone, it ends where it was, as a host stopped ends one.
    let moving = w.until(|moving| moving.get("copying").is_none()).await;
    assert_eq!(moving["started"], false);
    assert_eq!(moving["failed"]["error"], "Interrupted", "{moving}");
    assert!(moving["otherKeys"].is_array(), "{moving}");
    assert_eq!(w.cancel().await.0, 200);
    assert!(w.h.host.store.account(&w.did).unwrap().is_none());
}

#[tokio::test]
async fn stops_rather_than_move_without_what_it_cannot_read_or_renew() {
    let w = world().await;
    w.sign_in_to_move().await;
    // Its server not saying whether it holds spaces: the move stops before
    // the identity moves, rather than leave them behind.
    *w.old.undescribed.lock().unwrap() = true;
    let (status, moving) = w.copied(json!({})).await;
    assert_eq!((status, &moving["started"]), (200, &json!(false)));
    assert_eq!(moving["failed"]["error"], "UpstreamFailure", "{moving}");
    assert!(w.h.host.store.account(&w.did).unwrap().is_none());
    assert_eq!(*w.old.asked_code.lock().unwrap(), 0);
    *w.old.undescribed.lock().unwrap() = false;
    // A token about to lapse with nothing to renew it by: sign in again.
    *w.old.no_refresh.lock().unwrap() = true;
    *w.old.first_lasts.lock().unwrap() = 10;
    w.sign_in_to_move().await;
    let said = w.call("startAccountMove", Some(json!({}))).await;
    assert_eq!(error(&said), (400, "SignInAgain"));
}

#[tokio::test]
async fn asks_once_for_a_nonce_its_server_never_gives() {
    let w = world().await;
    w.sign_in_to_move().await;
    // A server that asks for a nonce and never gives one is asked once
    // more, then taken at its word, rather than asked forever.
    *w.old.nonceless.lock().unwrap() = true;
    let started = w.call("startAccountMove", Some(json!({})));
    let said = tokio::time::timeout(std::time::Duration::from_secs(20), started)
        .await
        .expect("an answer, not a loop");
    assert_ne!(said.0, 200, "{}", said.1);
}

#[tokio::test]
async fn gives_back_and_forgets_a_move_kept_a_day() {
    let w = world().await;
    w.sign_in_to_move().await;
    let store = &w.h.host.store;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let kept = store.move_of(&w.person, now).unwrap().unwrap();
    // Not yet a day: kept.
    assert_eq!(w.h.host.sweep_moves(now).await.unwrap(), 0);
    let day = 24 * 60 * 60_000;
    store
        .keep_move(&w.person, &kept.did, now - day - 1)
        .unwrap();
    assert_eq!(w.h.host.sweep_moves(now).await.unwrap(), 1);
    let revoked = w.old.revoked.lock().unwrap().clone();
    assert!(revoked.ends_with(&["rat2".to_string()]), "{revoked:?}");
    assert!(store.move_of(&w.person, now).unwrap().is_none());
}

#[tokio::test]
async fn signing_in_to_move_another_account_gives_back_the_one_before() {
    let w = world().await;
    // Their own account first, then the one they mean.
    let first = through(&w.h, "/console/move/login", &w.person, Some(&w.cookie)).await;
    assert_eq!(first.status(), 303);
    assert_eq!(w.call("getAccountMove", None).await.1["did"], w.person);
    w.sign_in_to_move().await;
    assert_eq!(w.call("getAccountMove", None).await.1["did"], w.did);
    // (rat1 the person's own sign-in, rat2 the move of their account.)
    assert_eq!(*w.old.revoked.lock().unwrap(), ["rat1", "rat2"]);
}

#[tokio::test]
async fn a_refresh_refused_ends_the_move_or_says_what_its_server_said() {
    let w = world().await;
    // A session about to lapse, whose server will not refresh it.
    *w.old.first_lasts.lock().unwrap() = 10;
    w.sign_in_to_move().await;
    *w.old.refuse_refresh.lock().unwrap() = Some("invalid_request");
    let said = w.call("startAccountMove", Some(json!({}))).await;
    assert_eq!(error(&said), (502, "UpstreamFailure"));
    // Its grant ended: sign in again, and the move is forgotten.
    *w.old.refuse_refresh.lock().unwrap() = Some("invalid_grant");
    let said = w.call("startAccountMove", Some(json!({}))).await;
    assert_eq!(error(&said), (400, "SignInAgain"));
    assert_eq!(w.call("getAccountMove", None).await, (200, json!({})));
}

#[tokio::test]
async fn a_move_ended_while_its_session_was_refreshed_stays_ended() {
    let w = world().await;
    *w.old.first_lasts.lock().unwrap() = 10;
    w.sign_in_to_move().await;
    // Cancelled as its server refreshes it: the refreshed session is not
    // kept, and its tokens are given back.
    *w.old.ends_move.lock().unwrap() = Some((w.h.host.store.clone(), w.person.clone()));
    let said = w.call("startAccountMove", Some(json!({}))).await;
    assert_eq!(error(&said), (400, "NotFound"));
    let given = w.old.tokens.lock().unwrap().last().cloned().unwrap();
    let revoked = w.old.revoked.lock().unwrap().clone();
    assert!(revoked.contains(&format!("r{given}")), "{revoked:?}");
    assert_eq!(w.call("getAccountMove", None).await, (200, json!({})));
}

#[tokio::test]
async fn a_console_sign_in_coming_back_to_the_move_callback_is_refused() {
    let w = world().await;
    let b = browser();
    let url = reqwest::Url::parse_with_params(
        &format!("{}/console/login", w.h.url),
        &[("handle", w.did.as_str())],
    )
    .unwrap();
    // Approved, then refused: either way, at the move's callback it is a
    // sign-in this browser did not start there, and nothing is kept.
    for refusal in [None, Some("access_denied")] {
        let started = b.get(url.clone()).send().await.unwrap();
        let login = set_cookie(&started, "group_host_login").unwrap();
        let approved = b.get(location(&started)).send().await.unwrap();
        let mut back = reqwest::Url::parse(&location(&approved)).unwrap();
        back.set_path("/console/move/callback");
        if let Some(error) = refusal {
            let state = back
                .query_pairs()
                .find(|(k, _)| k == "state")
                .unwrap()
                .1
                .into_owned();
            back.query_pairs_mut()
                .clear()
                .append_pair("error", error)
                .append_pair("state", &state)
                .append_pair("iss", &w.old.base());
        }
        let cookies = format!("{login}; {}", w.cookie);
        let res = b.get(back).header("cookie", cookies).send().await.unwrap();
        assert_eq!(res.status(), 400);
        assert!(
            res.text()
                .await
                .unwrap()
                .contains("did not start that sign-in")
        );
        assert_eq!(w.call("getAccountMove", None).await, (200, json!({})));
    }
}

#[tokio::test]
async fn a_move_sign_in_coming_back_to_the_console_callback_is_refused() {
    let w = world().await;
    let b = browser();
    let url = reqwest::Url::parse_with_params(
        &format!("{}/console/move/login", w.h.url),
        &[("handle", w.did.as_str())],
    )
    .unwrap();
    // Approved, then refused: either way, at the console's callback it is
    // a sign-in this browser did not start there, and no one signs in.
    for refusal in [None, Some("access_denied")] {
        let started = b
            .get(url.clone())
            .header("cookie", &w.cookie)
            .send()
            .await
            .unwrap();
        let login = set_cookie(&started, "group_host_login").unwrap();
        let approved = b.get(location(&started)).send().await.unwrap();
        let mut back = reqwest::Url::parse(&location(&approved)).unwrap();
        back.set_path("/console/callback");
        if let Some(error) = refusal {
            let state = back
                .query_pairs()
                .find(|(k, _)| k == "state")
                .unwrap()
                .1
                .into_owned();
            back.query_pairs_mut()
                .clear()
                .append_pair("error", error)
                .append_pair("state", &state)
                .append_pair("iss", &w.old.base());
        }
        let cookies = format!("{login}; {}", w.cookie);
        let res = b.get(back).header("cookie", cookies).send().await.unwrap();
        assert_eq!(res.status(), 400);
        assert_eq!(set_cookie(&res, "group_host_session"), None);
        let said = res.text().await.unwrap();
        assert!(said.contains("did not start that sign-in"), "{said}");
        assert_eq!(w.call("getAccountMove", None).await, (200, json!({})));
    }
}

#[test]
fn a_database_from_before_lets_its_sign_ins_under_way_go() {
    use group_host::store::{MIGRATIONS, Store};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("host.sqlite");
    drop(Store::open(&path).unwrap());
    // Back to before sign-ins went through atproto-client, a sign-in and
    // a move under way.
    let conn = rusqlite::Connection::open(&path).unwrap();
    let at = MIGRATIONS
        .iter()
        .position(|m| m.contains("CREATE TABLE move_session"))
        .unwrap();
    common::rewind(&conn, at);
    let login = "INSERT INTO console_login (state, did, issuer, token_endpoint, key, verifier, back, started) VALUES ('s', 'did:plc:a', 'https://pds.example', 'https://pds.example/token', x'00', 'v', '/', 1)";
    conn.execute(login, []).unwrap();
    let moving = "INSERT INTO account_move (mover, did, pds, issuer, token_endpoint, key, access, expires_at, started) VALUES ('did:plc:m', 'did:plc:a', 'https://pds.example', 'https://pds.example', 'https://pds.example/token', x'00', 'at', 1, 1)";
    conn.execute(moving, []).unwrap();
    drop(conn);
    // Opened, it lets them go, and keeps what comes after.
    let store = Store::open(&path).unwrap();
    assert_eq!(store.stores().states().take("s").unwrap(), None);
    assert!(store.move_of("did:plc:m", 2).unwrap().is_none());
    assert_eq!(store.keep_move("did:plc:m", "did:plc:a", 2).unwrap(), None);
    assert_eq!(store.sweep_moves(2).unwrap(), ["did:plc:a"]);
}
