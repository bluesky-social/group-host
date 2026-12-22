//! An app signing in to the host's OAuth server, as atproto's clients do:
//! a DPoP key, the nonce the server last gave, PKCE, and a pushed request.

#![allow(dead_code)]

use super::Running;
use super::groups::{INTERNAL, NS, auth, post};
use super::spaces::{Authority, now};
use atproto::{Curve, Keypair};
use atproto::{dpop, jose};
use reqwest::header::HeaderMap;
use serde_json::{Value as Json, json};
use std::sync::Mutex;

pub const REDIRECT: &str = "http://127.0.0.1/callback";
pub const WEB_REDIRECT: &str = "https://console.example.com/callback";

/// A loopback client asking for `scope`, redirecting to [`REDIRECT`].
pub fn loopback_id(scope: &str) -> String {
    let q = reqwest::Url::parse_with_params(
        "http://localhost",
        &[("redirect_uri", REDIRECT), ("scope", scope)],
    )
    .unwrap();
    q.to_string()
}

/// Fields a confidential client signs each request to the server with.
pub type Assert = Box<dyn Fn(&Running) -> Vec<(String, String)> + Send + Sync>;

pub struct App {
    pub id: String,
    pub key: Keypair,
    pub nonce: Mutex<Option<String>>,
    pub verifier: String,
    pub redirect_uri: &'static str,
    /// Fields every request to the server carries: a confidential
    /// client's assertion, made fresh each time.
    pub assert: Option<Assert>,
}

/// What the server answered: its status, body and headers.
pub struct Said {
    pub status: u16,
    pub body: Json,
    pub headers: HeaderMap,
}

impl Said {
    pub fn error(&self) -> (u16, &str) {
        (self.status, self.body["error"].as_str().unwrap_or_default())
    }
}

impl App {
    pub fn new(id: &str) -> App {
        App {
            id: id.into(),
            key: Keypair::generate(Curve::P256),
            nonce: Mutex::new(None),
            verifier: jose::random(32),
            redirect_uri: REDIRECT,
            assert: None,
        }
    }

    pub fn loopback(scope: &str) -> App {
        App::new(&loopback_id(scope))
    }

    /// A proof of `method` to `path`, as `claims` change it.
    pub fn proof_with(
        &self,
        h: &Running,
        method: &str,
        path: &str,
        change: impl Fn(&mut dpop::Claims),
    ) -> String {
        let url = format!("{}{path}", h.host.config.public_url);
        let mut claims = dpop::Claims::new(method, &url, now());
        claims.nonce = self.nonce.lock().unwrap().clone();
        change(&mut claims);
        dpop::sign(&self.key, &claims)
    }

    /// POSTs `form` to `path` once, with `proof` if any.
    pub async fn send(
        &self,
        h: &Running,
        path: &str,
        form: &[(&str, &str)],
        proof: Option<String>,
    ) -> Said {
        let mut fields: Vec<(String, String)> = vec![("client_id".into(), self.id.clone())];
        if let Some(assert) = &self.assert {
            fields.extend(assert(h));
        }
        for (k, v) in form {
            fields.retain(|(f, _)| f != k);
            fields.push((k.to_string(), v.to_string()));
        }
        fields.retain(|(_, v)| v != "\u{0}");
        let mut req = h.http.post(format!("{}{path}", h.url)).form(&fields);
        if let Some(proof) = proof {
            req = req.header("dpop", proof);
        }
        let res = req.send().await.unwrap();
        let (status, headers) = (res.status().as_u16(), res.headers().clone());
        if let Some(nonce) = headers.get("dpop-nonce") {
            *self.nonce.lock().unwrap() = Some(nonce.to_str().unwrap().into());
        }
        let body = res.json().await.unwrap_or(Json::Null);
        Said {
            status,
            body,
            headers,
        }
    }

    /// POSTs `form` to `path` with a fresh proof, once more with the
    /// server's nonce if it asks for one. A field given as "\0" is left out.
    pub async fn post(&self, h: &Running, path: &str, form: &[(&str, &str)]) -> Said {
        let said = self
            .send(
                h,
                path,
                form,
                Some(self.proof_with(h, "POST", path, |_| {})),
            )
            .await;
        if said.error() != (400, "use_dpop_nonce") {
            return said;
        }
        self.send(
            h,
            path,
            form,
            Some(self.proof_with(h, "POST", path, |_| {})),
        )
        .await
    }

    /// The form of a pushed request, as `form` changes it.
    pub fn request<'a>(
        &'a self,
        challenge: &'a str,
        form: &[(&'a str, &'a str)],
    ) -> Vec<(&'a str, &'a str)> {
        let mut fields = vec![
            ("response_type", "code"),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("state", "st4te"),
        ];
        for (k, v) in form {
            fields.retain(|(f, _)| f != k);
            fields.push((k, v));
        }
        fields
    }

    /// Pushes a plain request: what the server said.
    pub async fn push_said(&self, h: &Running) -> Said {
        let challenge = jose::sha256(&self.verifier);
        self.post(h, "/oauth/par", &self.request(&challenge, &[]))
            .await
    }

    /// Pushes a request, as `form` changes it: its request_uri.
    pub async fn push(&self, h: &Running, form: &[(&str, &str)]) -> String {
        let challenge = jose::sha256(&self.verifier);
        let said = self
            .post(h, "/oauth/par", &self.request(&challenge, form))
            .await;
        assert_eq!(said.status, 201, "{}", said.body);
        said.body["request_uri"].as_str().unwrap().to_string()
    }

    /// Exchanges the code a redirect carries.
    pub async fn exchange(&self, h: &Running, redirect: &str) -> Said {
        let code = param(redirect, "code").unwrap();
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", self.redirect_uri),
            ("code_verifier", self.verifier.as_str()),
        ];
        self.post(h, "/oauth/token", &form).await
    }

    pub async fn refresh(&self, h: &Running, refresh_token: &str) -> Said {
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ];
        self.post(h, "/oauth/token", &form).await
    }

    /// Signs in as `group`, `member` approving: the token response.
    pub async fn sign_in(&self, h: &Running, member: &Authority, group: &str) -> Json {
        let request_uri = self.push(h, &[]).await;
        let (status, approved) = approve(h, member, &request_uri, group).await;
        assert_eq!(status, 200, "{approved}");
        let said = self
            .exchange(h, approved["redirectUrl"].as_str().unwrap())
            .await;
        assert_eq!(said.status, 200, "{}", said.body);
        said.body
    }
}

impl App {
    /// A proof of a request to a resource, hashing `token`.
    pub fn resource_proof(&self, h: &Running, method: &str, nsid: &str, token: &str) -> String {
        self.proof_with(h, method, &format!("/xrpc/{nsid}"), |c| {
            c.ath = Some(jose::sha256(token));
        })
    }

    /// Calls `nsid` with `token` and a fresh proof, `body` as JSON (a POST)
    /// or none (a GET), once more with the server's nonce if it asks.
    pub async fn call(&self, h: &Running, nsid: &str, token: &str, body: Option<&Json>) -> Said {
        let said = self.call_once(h, nsid, token, body).await;
        let stale = said
            .headers
            .get("www-authenticate")
            .is_some_and(|v| v.to_str().unwrap().contains("use_dpop_nonce"));
        if !stale {
            return said;
        }
        self.call_once(h, nsid, token, body).await
    }

    async fn call_once(&self, h: &Running, nsid: &str, token: &str, body: Option<&Json>) -> Said {
        let url = format!("{}/xrpc/{nsid}", h.url);
        let (method, req) = match body {
            Some(b) => ("POST", h.http.post(url).json(b)),
            None => ("GET", h.http.get(url)),
        };
        let req = req
            .header("authorization", format!("DPoP {token}"))
            .header("dpop", self.resource_proof(h, method, nsid, token));
        self.said(req).await
    }

    /// What the server said to `req`, its nonce kept.
    pub async fn said(&self, req: reqwest::RequestBuilder) -> Said {
        let res = req.send().await.unwrap();
        let (status, headers) = (res.status().as_u16(), res.headers().clone());
        if let Some(nonce) = headers.get("dpop-nonce") {
            *self.nonce.lock().unwrap() = Some(nonce.to_str().unwrap().into());
        }
        let body = res.json().await.unwrap_or(Json::Null);
        Said {
            status,
            body,
            headers,
        }
    }
}

/// A group token from `getGroupAuth` for `who` in `group`, for `space`,
/// bound to `app`'s key: what it answered, once more with the nonce if
/// asked.
pub async fn group_token(
    h: &Running,
    app: &App,
    who: &Authority,
    group: &str,
    space: &str,
) -> Said {
    let lxm = format!("{INTERNAL}.getGroupAuth");
    let send = || {
        let (k, v) = auth(h, who, &lxm);
        h.http
            .post(format!("{}/xrpc/{lxm}", h.url))
            .json(&json!({"group": group, "space": space}))
            .header(k, v)
            .header(
                "dpop",
                app.proof_with(h, "POST", &format!("/xrpc/{lxm}"), |_| {}),
            )
    };
    let said = app.said(send()).await;
    let stale = said
        .headers
        .get("www-authenticate")
        .is_some_and(|v| v.to_str().unwrap().contains("use_dpop_nonce"));
    if !stale {
        return said;
    }
    app.said(send()).await
}

impl App {
    /// A group token for `group`'s `space`, as `who`: the console's way
    /// to write as the group.
    pub async fn token_for(
        &self,
        h: &Running,
        who: &Authority,
        group: &str,
        space: &str,
    ) -> String {
        let said = group_token(h, self, who, group, space).await;
        assert_eq!(said.status, 200, "{}", said.body);
        said.body["accessJwt"].as_str().unwrap().to_string()
    }

    /// Uploads `bytes`, of the type `mime`, with `token`.
    pub async fn upload(&self, h: &Running, token: &str, bytes: Vec<u8>, mime: &str) -> Said {
        let nsid = "com.atproto.repo.uploadBlob";
        let send = || {
            h.http
                .post(format!("{}/xrpc/{nsid}", h.url))
                .header("authorization", format!("DPoP {token}"))
                .header("dpop", self.resource_proof(h, "POST", nsid, token))
                .header("content-type", mime)
                .body(bytes.clone())
        };
        let said = self.said(send()).await;
        let stale = said
            .headers
            .get("www-authenticate")
            .is_some_and(|v| v.to_str().unwrap().contains("use_dpop_nonce"));
        if !stale {
            return said;
        }
        self.said(send()).await
    }

    /// Puts `record` as the group in `space`, at `collection/rkey`, with
    /// `token`.
    pub async fn put(
        &self,
        h: &Running,
        token: &str,
        space: &str,
        collection: &str,
        rkey: &str,
        record: Json,
    ) -> Said {
        let group = atproto::space::SpaceRef::parse(space).unwrap().authority;
        let body = json!({"repo": group, "space": space, "collection": collection, "rkey": rkey, "record": record});
        self.call(h, "com.atproto.space.putRecord", token, Some(&body))
            .await
    }
}

/// Gives `group` a PNG of `bytes` for its avatar, as `who` does from the
/// console, its about record naming it `name`: the blob.
pub async fn give_avatar(
    h: &Running,
    who: &Authority,
    group: &str,
    name: &str,
    bytes: &[u8],
) -> Json {
    let app = App::new("console");
    let meta = format!("at:space/{group}/{NS}.meta/self");
    let token = app.token_for(h, who, group, &meta).await;
    let said = app.upload(h, &token, bytes.to_vec(), "image/png").await;
    assert_eq!(said.status, 200, "{}", said.body);
    let blob = said.body["blob"].clone();
    let about = json!({"$type": format!("{NS}.about"), "displayName": name, "avatar": blob});
    let collection = format!("{NS}.about");
    let said = app.put(h, &token, &meta, &collection, "self", about).await;
    assert_eq!(said.status, 200, "{}", said.body);
    blob
}

/// `nsid`, a write as `group` in the inbox `inbox`, made for `who` with a
/// group token for it, `body` given its repo and, unless it names one,
/// its space: what it answered, or why there was no token.
pub async fn inbox_write(
    h: &Running,
    who: &Authority,
    group: &str,
    inbox: &str,
    nsid: &str,
    mut body: Json,
) -> Said {
    let app = App::new("console");
    let given = group_token(h, &app, who, group, inbox).await;
    if given.status != 200 {
        return given;
    }
    let token = given.body["accessJwt"].as_str().unwrap();
    body["repo"] = json!(group);
    if body.get("space").is_none() {
        body["space"] = json!(inbox);
    }
    app.call(h, nsid, token, Some(&body)).await
}

/// `nsid` as `group`, for `who` with a group token for `space`: `body`
/// as JSON (a POST), or none (a GET, its query in `nsid`). What it
/// answered, or why there was no token.
pub async fn as_group(
    h: &Running,
    who: &Authority,
    group: &str,
    space: &str,
    nsid: &str,
    body: Option<&Json>,
) -> Said {
    let app = App::new("console");
    let given = group_token(h, &app, who, group, space).await;
    if given.status != 200 {
        return given;
    }
    let token = given.body["accessJwt"].as_str().unwrap();
    app.call(h, nsid, token, body).await
}

/// Makes `group`'s space of `kind` at `skey` under `policy`, as `who`
/// would from the console: its URI.
pub async fn make_space(
    h: &Running,
    who: &Authority,
    group: &str,
    kind: &str,
    skey: &str,
    policy: Json,
) -> String {
    let uri = format!("at:space/{group}/{kind}/{skey}");
    let body = json!({"spaceType": kind, "skey": skey, "policy": policy});
    let nsid = "com.atproto.space.createSpace";
    let said = as_group(h, who, group, &uri, nsid, Some(&body)).await;
    assert_eq!(said.status, 200, "{}", said.body);
    uri
}

/// `member` approves `request_uri` for `group`.
pub async fn approve(
    h: &Running,
    member: &Authority,
    request_uri: &str,
    group: &str,
) -> (u16, Json) {
    let lxm = format!("{INTERNAL}.approveAuthorization");
    let body = json!({"requestUri": request_uri, "group": group});
    post(h, &lxm, &body, &[auth(h, member, &lxm)]).await
}

/// The value of `name` in a URL's query, or its fragment's.
pub fn param(url: &str, name: &str) -> Option<String> {
    let url = reqwest::Url::parse(url).unwrap();
    let fragment = url.fragment().unwrap_or_default();
    let from_fragment = reqwest::Url::parse(&format!("http://x/?{fragment}")).unwrap();
    url.query_pairs()
        .chain(from_fragment.query_pairs().collect::<Vec<_>>())
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.to_string())
}

/// Runs `sql` on the host's database, as time passing would.
pub fn age(h: &Running, sql: &str) {
    let conn = rusqlite::Connection::open(h.data.path().join("host.sqlite")).unwrap();
    conn.execute(sql, []).unwrap();
}

/// The metadata of an authorization server at `base` calling itself
/// `issuer`, whole as atproto's profile asks of one: PAR required, client
/// metadata documents taken, and each list holding what it must.
pub fn server_metadata(issuer: &str, base: &str) -> Json {
    json!({
        "issuer": issuer,
        "pushed_authorization_request_endpoint": format!("{base}/par"),
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "revocation_endpoint": format!("{base}/revoke"),
        "require_pushed_authorization_requests": true,
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": true,
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none", "private_key_jwt"],
        "token_endpoint_auth_signing_alg_values_supported": ["ES256"],
        "scopes_supported": ["atproto"],
        "dpop_signing_alg_values_supported": ["ES256"],
        "prompt_values_supported": ["login", "consent", "create"],
    })
}
