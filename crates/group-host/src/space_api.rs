//! The `com.atproto.space.*` methods a repo host answers for its accounts'
//! repos in spaces: reading them, for whoever holds a credential the
//! space's authority issued, each answer vouched for with a MAC (an HTTP
//! Message Signature) under a secret agreed for the request; and being told
//! credentials are revoked.

use crate::Host;
use crate::api::{Params, invalid, page, paged, param};
use crate::oauth_resource::Refusal;
use crate::store::{Account, Record, SpaceHead};
use crate::time::now_millis;
use crate::token_writes::missing;
use crate::xrpc::internal;
use atproto::jose;
use atproto::space::{
    COMMIT_MAC, Commit, LtHash, MacRequest, RECORD_MAC, SpaceRecordUri, SpaceRef, decapsulate,
    mac_headers, read_accept_signature, record_header, star,
};
use atproto::space_auth::{self, CLOCK_SKEW, CREDENTIAL_MAX_AGE, Expect, Kind, TokenError};
use atproto::{Cid, drisl, syntax};
use atproto_server::Error;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use std::sync::Arc;

/// The method an authority revokes credentials with.
pub const NOTIFY_REVOKED: &str = "com.atproto.space.notifyCredentialsRevoked";

pub(crate) fn unauthorized(code: &'static str, message: impl Into<String>) -> Error {
    Error::new(StatusCode::UNAUTHORIZED, code, message)
}

pub(crate) fn refused(e: TokenError) -> Error {
    unauthorized(e.code, e.message)
}

pub(crate) fn now() -> u64 {
    now_millis() as u64 / 1000
}

/// What a read in a space asks of: the account whose repo it is, and the
/// space, once the caller's credential lets them read it, or the
/// account's own session reads its own repo there.
struct Asked {
    account: Account,
    space: String,
    /// Asked with the account's own session, not a space credential.
    session: bool,
}

/// The token of `headers`' `Authorization` under `scheme` (upper case),
/// read as the reference reads the header: none without one, with an
/// empty one, or with one of another scheme it knows (`Bearer`, `DPoP`,
/// `Basic`, `Atproto-Space-Credential`), matched whatever its case; one
/// not two words, or of a scheme it does not know, refused (400
/// `InvalidToken`).
fn authorization<'a>(headers: &'a HeaderMap, scheme: &str) -> Result<Option<&'a str>, Error> {
    // A value not ASCII is no two words.
    let value = headers
        .get(header::AUTHORIZATION)
        .map(|v| v.to_str().unwrap_or("-"));
    let Some(value) = value.filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let words: Vec<&str> = value.split(' ').collect();
    let [named, token] = words[..] else {
        let said = "Malformed authorization header";
        return Err(Error::invalid_request(said).named("InvalidToken"));
    };
    match named.to_ascii_uppercase().as_str() {
        s if s == scheme => Ok(Some(token)),
        "BEARER" | "DPOP" | "BASIC" | "ATPROTO-SPACE-CREDENTIAL" => Ok(None),
        _ => {
            let said = format!("Unsupported authorization type: {named}");
            Err(Error::invalid_request(said).named("InvalidToken"))
        }
    }
}

/// Checks the request's space credential (`Authorization:
/// Atproto-Space-Credential <jwt>`): issued by the space's authority, for
/// this space and this repo, unrevoked, and the request signed with the key
/// it is bound to. A header not two words, or of a scheme the reference
/// does not know, is a bad request (`InvalidToken`); none, or one of
/// another scheme it knows, `MissingJwt`.
pub(crate) async fn credential(
    host: &Host,
    headers: &HeaderMap,
    space: &str,
    repo: &str,
) -> Result<(), Error> {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let jwt = authorization(headers, "ATPROTO-SPACE-CREDENTIAL")?;
    let jwt = jwt.ok_or_else(|| unauthorized("MissingJwt", "missing space credential"))?;
    let (_, token) = space_auth::parse(Kind::Credential, jwt).map_err(refused)?;
    if !syntax::is_did(&token.iss) {
        return Err(unauthorized(
            "BadJwt",
            "space credential issuer is not a DID",
        ));
    }
    let issued_for = SpaceRef::parse(&token.sub)
        .map_err(|_| unauthorized("BadJwtSub", "space credential subject is not a space"))?;
    if token.iss != issued_for.authority {
        return Err(unauthorized(
            "BadJwtIss",
            "space credential issuer is not the space authority",
        ));
    }
    // The space it is for is held to the one asked for last, as the
    // reference does: a credential for another space is a bad request,
    // not a bad token.
    let expect = Expect {
        aud: None,
        sub: None,
    };
    let check =
        |key: &atproto::PublicKey| space_auth::verify(Kind::Credential, jwt, key, &expect, now());
    let checked = host.identity.with_key(&token.iss, check).await;
    let no_key = |e| {
        unauthorized(
            "BadJwtIss",
            format!("no signing key for {}: {e}", token.iss),
        )
    };
    checked.map_err(no_key)?.map_err(refused)?;
    let audience = text("atproto-space-audience").filter(|a| syntax::is_did(a));
    let audience = audience.ok_or_else(|| {
        unauthorized("BadSpaceSignature", "missing or invalid space audience DID")
    })?;
    let cnf = token.cnf.as_deref().unwrap_or_default();
    space_auth::verify_request(text, cnf).map_err(refused)?;
    let revoked = host.store.revoked(&token.sub, &token.jti, now() as i64);
    if revoked.map_err(internal)? {
        return Err(unauthorized(
            "CredentialRevoked",
            "space credential has been revoked",
        ));
    }
    if audience != repo {
        return Err(unauthorized(
            "BadSpaceAudience",
            "the space audience is not the repo asked for",
        ));
    }
    if token.sub != space {
        return Err(Error::new(
            StatusCode::BAD_REQUEST,
            "InvalidCredential",
            "the space credential is not for this space",
        ));
    }
    Ok(())
}

/// The space and repo a read of `nsid` names, once its credential is
/// checked: a space credential, or a session of the group whose repo it
/// is, whose scope reads its own records there, as an account's session
/// reads its own repo on a PDS.
async fn asked(host: &Host, p: &Params, headers: &HeaderMap, nsid: &str) -> Result<Asked, Refusal> {
    let space = param(p, "space")?;
    let space = SpaceRef::parse(space).map_err(|e| invalid(e.to_string()))?;
    let repo = param(p, "repo")?;
    let scheme = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let scheme = scheme
        .and_then(|a| a.split_once(' '))
        .map(|(s, _)| s.to_ascii_lowercase());
    let session = matches!(scheme.as_deref(), Some("bearer" | "dpop"));
    match session {
        true => {
            let acting = host.acting(headers, "GET", &format!("/xrpc/{nsid}"))?;
            if acting.grant.group != repo {
                return Err(no_repo(repo).into());
            }
            if !acting.permissions.space(&space, None, "read_self") {
                return Err(missing(format!("space:{}?action=read_self", space.kind)).into());
            }
            // And a member who reads it now: in its own space as the policy
            // says; in another's, one who may act as the group anywhere. In
            // a space of its own never made, there is nothing to read, and
            // the read answers so, as on a PDS.
            let (group, member) = (&acting.grant.group, &acting.grant.member);
            let uri = space.to_string();
            let hosted = host.store.space(&uri).map_err(internal)?;
            let reads = match (space.authority == *group, hosted) {
                (true, Some(hosted)) => {
                    host.member_reads(&uri, &hosted, member).map_err(internal)?
                }
                (true, None) => true,
                (false, _) => host.may_issue(group, member)?,
            };
            if !reads {
                return Err(not_authorized().into());
            }
        }
        false => credential(host, headers, &space.to_string(), repo).await?,
    }
    let account = host.store.account(repo).map_err(internal)?;
    let account = account
        .filter(|a| a.did == repo)
        .ok_or_else(|| no_repo(repo))?;
    host.active(&account.did)?;
    let space = space.to_string();
    Ok(Asked {
        account,
        space,
        session,
    })
}

fn no_repo(repo: &str) -> Error {
    Error::new(
        StatusCode::BAD_REQUEST,
        "RepoNotFound",
        format!("no repo {repo} here"),
    )
}

fn not_authorized() -> Error {
    Error::new(
        StatusCode::FORBIDDEN,
        "NotAuthorized",
        "you do not read this space",
    )
}

/// A MAC a read asks for, and the secret agreed with its key share.
struct Mac {
    request: MacRequest,
    profile: &'static str,
    secret: [u8; 32],
}

fn bad_mac(message: impl Into<String>) -> Error {
    Error::new(StatusCode::BAD_REQUEST, "InvalidSpaceMac", message)
}

fn bad_cursor(message: &str) -> Error {
    Error::new(StatusCode::BAD_REQUEST, "InvalidCursor", message)
}

/// The MAC of `profile` the request's `Accept-Signature` asks for. A read
/// with a space credential must ask for one; the account's own session
/// may ask for none, and a header that asks for none of `profile`, as one
/// tagged otherwise or empty does, asks for none.
fn mac(headers: &HeaderMap, asked: &Asked, profile: &'static str) -> Result<Option<Mac>, Error> {
    let request = match headers.get("accept-signature").map(|v| v.to_str()) {
        None => None,
        Some(Err(_)) => return Err(bad_mac("an Accept-Signature that is not a Dictionary")),
        Some(Ok(header)) => {
            read_accept_signature(header, profile).map_err(|e| bad_mac(e.message()))?
        }
    };
    let request = match (request, asked.session) {
        (Some(request), _) => request,
        (None, true) => return Ok(None),
        (None, false) => {
            let message = format!("a MAC must be asked for with tag \"{profile}\"");
            return Err(bad_mac(message));
        }
    };
    let account = &asked.account;
    // The share is a P-256 key, as reading the request checked, and so is
    // every account's KEM key.
    let secret = decapsulate(&account.kem, &request.key_share).expect("a P-256 key share");
    Ok(Some(Mac {
        request,
        profile,
        secret,
    }))
}

/// An answer for one reader: not kept by a shared cache, and varying with
/// the credential and the MAC asked for; with a MAC, `vouched` the covered
/// header's value, and the MAC's headers exposed to a browser app.
fn private(mut res: Response, vouched: Option<(&Mac, String)>) -> Response {
    let headers = res.headers_mut();
    headers.insert(header::CACHE_CONTROL, "private".parse().unwrap());
    headers.insert(
        header::VARY,
        "authorization, accept-signature".parse().unwrap(),
    );
    if let Some((mac, value)) = vouched {
        let expose = format!("{}, signature-input, signature", mac.profile);
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            expose.parse().unwrap(),
        );
        // The covered header is the host's own, and the request was read
        // by `read_accept_signature`: a Dictionary holds both.
        let vouching = mac_headers(&mac.request, mac.profile, &value, &mac.secret);
        for (name, value) in vouching.expect("a MAC of a header the host wrote") {
            let name = HeaderName::try_from(name).expect("a MAC header's name");
            headers.insert(name, value.parse().expect("a MAC header is ASCII"));
        }
    }
    res
}

/// The answer of a read that may vouch for what it answers, once it is
/// past the reader's credential: varying with `Accept-Signature`
/// whatever it says, a refusal of the MAC asked for too.
fn varied(answer: Result<Response, Error>) -> Answer {
    let mut res = answer.unwrap_or_else(IntoResponse::into_response);
    let vary = res.headers_mut().entry(header::VARY);
    vary.or_insert(HeaderValue::from_static("accept-signature"));
    Ok(res)
}

/// The repo's commit, from its state.
fn commit(asked: &Asked, head: &SpaceHead) -> Commit {
    let hash = LtHash::from_state(&head.state).expect("a state the host wrote");
    Commit {
        repo: asked.account.did.clone(),
        space: asked.space.clone(),
        rev: head.rev.clone(),
        data: hash.digest(),
    }
}

fn commit_json(c: &Commit) -> Value {
    json!({
        "ver": atproto::space::COMMIT_VERSION,
        "repo": c.repo,
        "space": c.space,
        "rev": c.rev,
        "data": atproto::Value::Bytes(c.data.to_vec()).to_json(),
    })
}

fn no_repo_in(space: &str) -> Error {
    Error::new(
        StatusCode::BAD_REQUEST,
        "RepoNotFound",
        format!("no repo in {space}"),
    )
}

fn head(host: &Host, asked: &Asked) -> Result<SpaceHead, Error> {
    let head = host
        .store
        .space_head(&asked.account.did, &asked.space)
        .map_err(internal)?;
    head.ok_or_else(|| no_repo_in(&asked.space))
}

fn value(bytes: &[u8]) -> Value {
    drisl::decode(bytes)
        .expect("a record the host wrote")
        .to_json()
}

/// A record's URI in a space: the space's, then the repo and the path.
fn uri(asked: &Asked, collection: &str, rkey: &str) -> String {
    format!("{}/{}/{collection}/{rkey}", asked.space, asked.account.did)
}

type Answer = Result<Response, Refusal>;

pub async fn get_record(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let asked = asked(&host, &p, &headers, "com.atproto.space.getRecord").await?;
    varied(record(&host, &p, &headers, &asked))
}

/// One record, vouched for by its URI and CID if a MAC is asked for.
fn record(host: &Host, p: &Params, headers: &HeaderMap, asked: &Asked) -> Result<Response, Error> {
    let mac = mac(headers, asked, RECORD_MAC)?;
    let (collection, rkey) = (param(p, "collection")?, param(p, "rkey")?);
    let found = host
        .store
        .space_record(&asked.account.did, &asked.space, collection, rkey)
        .map_err(internal)?;
    let uri = uri(asked, collection, rkey);
    let record = found.ok_or_else(|| {
        Error::new(
            StatusCode::BAD_REQUEST,
            "RecordNotFound",
            format!("no record {uri}"),
        )
    })?;
    let vouched = record_header(&uri, &record.cid.to_string()).map_err(internal)?;
    let body = json!({"uri": uri, "cid": record.cid.to_string(), "value": value(&record.value)});
    Ok(private(
        Json(body).into_response(),
        mac.as_ref().map(|m| (m, vouched)),
    ))
}

/// Where a `listRecords` cursor, a record's URI, starts the page: the
/// paths of this repo's records below it. A client may build one for a
/// key, whose record need not be there; any other is refused.
fn below<'a>(cursor: &'a str, asked: &Asked) -> Result<&'a str, Error> {
    let repo = format!("{}/{}/", asked.space, asked.account.did);
    let named = SpaceRecordUri::parse(cursor).ok();
    let path = named.and(cursor.strip_prefix(&repo));
    path.ok_or_else(|| bad_cursor("the cursor is not a record of this repo"))
}

pub async fn list_records(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let asked = asked(&host, &p, &headers, "com.atproto.space.listRecords").await?;
    let limit = page(&p, 50, 1000)?;
    let flag = |name: &str| p.get(name).is_some_and(|v| v == "true");
    let cursor = p.get("cursor").map(|c| below(c, &asked)).transpose()?;
    let collection = p.get("collection").map(String::as_str);
    let did = &asked.account.did;
    let records = host
        .store
        .space_list(did, &asked.space, collection, cursor, limit, false)
        .map_err(internal)?;
    let cursor = records
        .last()
        .filter(|_| records.len() == limit as usize)
        .map(|r: &Record| uri(&asked, &r.collection, &r.rkey));
    let records: Vec<Value> = records
        .iter()
        .map(|r| {
            let mut entry =
                json!({"collection": r.collection, "rkey": r.rkey, "cid": r.cid.to_string()});
            if !flag("excludeValues") {
                entry["value"] = value(&r.value);
            }
            entry
        })
        .collect();
    let body = paged(json!({ "records": records }), cursor);
    Ok(private(Json(body).into_response(), None))
}

/// The whole repo, as a STAR archive, its commit vouched for.
pub async fn get_repo(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let asked = asked(&host, &p, &headers, "com.atproto.space.getRepo").await?;
    varied(repo_star(&host, &headers, &asked))
}

fn repo_star(host: &Host, headers: &HeaderMap, asked: &Asked) -> Result<Response, Error> {
    let mac = mac(headers, asked, COMMIT_MAC)?;
    let head = head(host, asked)?;
    let records = host
        .store
        .space_records(&asked.account.did, &asked.space)
        .map_err(internal)?;
    let commit = commit(asked, &head);
    let res = (
        [(header::CONTENT_TYPE, "application/vnd.dasl.star")],
        star(&commit, &records),
    );
    let vouched = commit.header().map_err(internal)?;
    Ok(private(
        res.into_response(),
        mac.as_ref().map(|m| (m, vouched)),
    ))
}

pub async fn get_latest_commit(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let asked = asked(&host, &p, &headers, "com.atproto.space.getLatestCommit").await?;
    varied(latest_commit(&host, &headers, &asked))
}

fn latest_commit(host: &Host, headers: &HeaderMap, asked: &Asked) -> Result<Response, Error> {
    let mac = mac(headers, asked, COMMIT_MAC)?;
    let commit = commit(asked, &head(host, asked)?);
    let body = json!({"commit": commit_json(&commit)});
    let vouched = commit.header().map_err(internal)?;
    Ok(private(
        Json(body).into_response(),
        mac.as_ref().map(|m| (m, vouched)),
    ))
}

/// The changes after `since`, a page at a time; each page carries the
/// repo's current commit, vouched for, for the syncer to check its running
/// set hash against once it reaches the last.
pub async fn list_repo_ops(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let asked = asked(&host, &p, &headers, "com.atproto.space.listRepoOps").await?;
    varied(repo_ops(&host, &p, &headers, &asked))
}

fn repo_ops(
    host: &Host,
    p: &Params,
    headers: &HeaderMap,
    asked: &Asked,
) -> Result<Response, Error> {
    let mac = mac(headers, asked, COMMIT_MAC)?;
    let limit = page(p, 100, 1000)?;
    let after = match p.get("cursor") {
        Some(c) => c
            .split_once('/')
            .and_then(|(rev, idx)| Some((rev, idx.parse().ok()?)))
            .ok_or_else(|| bad_cursor("malformed cursor"))?,
        // Every op of a revision after `since`, or every op.
        None => (p.get("since").map_or("", String::as_str), i64::MAX),
    };
    let (ops, head) = host
        .store
        .space_ops(&asked.account.did, &asked.space, after, limit)
        .map_err(internal)?;
    let head = head.ok_or_else(|| no_repo_in(&asked.space))?;
    let commit = commit(asked, &head);
    // A full page may not be the end: a cursor to go on from.
    let cursor = ops
        .last()
        .filter(|_| ops.len() == limit as usize)
        .map(|op| format!("{}/{}", op.rev, op.idx));
    let exclude = p.get("excludeValues").is_some_and(|v| v == "true");
    let ops: Vec<Value> = ops
        .iter()
        .map(|op| {
            let mut entry = json!({
                "rev": op.rev,
                "collection": op.collection,
                "rkey": op.rkey,
                "cid": op.cid.map(|c| c.to_string()),
                "prev": op.prev.map(|c| c.to_string()),
            });
            if let Some(v) = op.value.as_deref().filter(|_| !exclude) {
                entry["value"] = value(v);
            }
            entry
        })
        .collect();
    let body = paged(json!({"ops": ops, "commit": commit_json(&commit)}), cursor);
    let vouched = commit.header().map_err(internal)?;
    Ok(private(
        Json(body).into_response(),
        mac.as_ref().map(|m| (m, vouched)),
    ))
}

/// A blob a record of the repo in the space references, served as a
/// download, as `com.atproto.sync.getBlob` serves one.
pub async fn get_blob(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let asked = asked(&host, &p, &headers, "com.atproto.space.getBlob").await?;
    let cid = param(&p, "cid")?;
    let cid = Cid::parse(cid).map_err(|e| invalid(format!("cid: {e}")))?;
    let not_found = || {
        Error::new(
            StatusCode::BAD_REQUEST,
            "BlobNotFound",
            format!("no blob {cid} in this repo"),
        )
    };
    // Whether a blob no record here references exists is not the reader's.
    let did = &asked.account.did;
    let referenced = host.store.space_has_blob(did, &asked.space, &cid);
    if !referenced.map_err(internal)? {
        return Err(not_found().into());
    }
    let found = host.read_blob(did, &cid).map_err(internal)?;
    let (blob, bytes) = found.ok_or_else(not_found)?;
    let headers = [
        (header::CONTENT_TYPE, blob.mime_type),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        // A download, never shown in place.
        (
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{cid}\""),
        ),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox".to_string(),
        ),
    ];
    Ok(private((headers, bytes).into_response(), None))
}

pub async fn list_blobs(
    State(host): State<Arc<Host>>,
    Query(p): Query<Params>,
    headers: HeaderMap,
) -> Answer {
    let asked = asked(&host, &p, &headers, "com.atproto.space.listBlobs").await?;
    let limit = page(&p, 500, 1000)?;
    let cursor = p.get("cursor").map(String::as_str);
    let cids = host
        .store
        .space_blobs(&asked.account.did, &asked.space, cursor, limit)
        .map_err(internal)?;
    let cursor = cids
        .last()
        .filter(|_| cids.len() == limit as usize)
        .map(ToString::to_string);
    let cids: Vec<String> = cids.iter().map(ToString::to_string).collect();
    Ok(private(
        Json(paged(json!({ "cids": cids }), cursor)).into_response(),
        None,
    ))
}

/// Who a service-auth token says calls: its `iss` as written, a service's
/// `#fragment` and all, and its `aud`, if it names one.
pub(crate) struct Called {
    pub iss: String,
    pub aud: Option<String>,
}

impl Called {
    /// The account calling: `iss` without a service's `#fragment`.
    pub fn account(&self) -> &str {
        self.iss.split('#').next().unwrap_or_default()
    }
}

/// The request's service auth (`Authorization: Bearer`) for `lxm`,
/// checked as the reference's XRPC server checks one, in its order and
/// by its names: none, or a scheme it takes for something else (`Basic`,
/// `DPoP`, a space credential), `MissingJwt`; a scheme it does not know,
/// or a header not two words, 400 `InvalidToken`; then a token not three
/// parts of JSON with an `alg` and a numeric `exp`, `BadJwt`; of an OAuth
/// or DPoP `typ`, `BadJwtType`; lapsed, `JwtExpired`; an audience `ours`
/// refuses, its refusal, before any key is read; for another method,
/// `BadJwtLexiconMethod`; from no DID (or a DID and a service's
/// fragment), `BadJwtIss`; from one whose key cannot be read,
/// `AuthenticationRequired`; and not signed with that key, low-S or not,
/// `BadJwtSignature`.
pub(crate) async fn service_caller(
    host: &Host,
    headers: &HeaderMap,
    lxm: &str,
    ours: impl Fn(Option<&str>) -> Result<(), Error>,
) -> Result<Called, Error> {
    let token = authorization(headers, "BEARER")?;
    let token = token.ok_or_else(|| unauthorized("MissingJwt", "missing jwt"))?;
    let bad = || unauthorized("BadJwt", "poorly formatted jwt");
    let parts: Vec<&str> = token.split('.').collect();
    let [header, claims, signature] = parts[..] else {
        return Err(bad());
    };
    let header = jose::json_of(header).filter(|h| h["alg"].is_string());
    let header = header.ok_or_else(bad)?;
    if let Some(typ @ ("at+jwt" | "refresh+jwt" | "dpop+jwt")) = header["typ"].as_str() {
        let said = format!("Invalid jwt type \"{typ}\"");
        return Err(unauthorized("BadJwtType", said));
    }
    let claims = jose::json_of(claims).filter(|c| c["exp"].is_number());
    let claims = claims.ok_or_else(bad)?;
    // The reference's clock reads milliseconds: it is past at `exp` itself.
    if claims["exp"].as_f64().unwrap_or_default() <= now() as f64 {
        return Err(unauthorized("JwtExpired", "jwt expired"));
    }
    let aud = claims["aud"].as_str();
    ours(aud)?;
    if claims["lxm"].as_str() != Some(lxm) {
        let said = format!("a token not for {lxm}");
        return Err(unauthorized("BadJwtLexiconMethod", said));
    }
    let iss = claims["iss"].as_str().unwrap_or_default();
    let did = match iss.split_once('#') {
        Some((did, service)) if !service.is_empty() && !service.contains('#') => did,
        Some(_) => "",
        None => iss,
    };
    if !syntax::is_did(did) {
        return Err(unauthorized("BadJwtIss", "jwt iss is not a valid did"));
    }
    let signed = &token[..token.len() - signature.len() - 1];
    let signature = jose::unb64(signature).unwrap_or_default();
    let alg = header["alg"].as_str();
    let check = |key: &atproto::PublicKey| {
        let ok =
            alg == Some(key.curve().alg()) && key.verify_either_s(signed.as_bytes(), &signature);
        ok.then_some(()).ok_or(())
    };
    let checked = host.identity.with_key(did, check).await;
    let no_key = |e| unauthorized("AuthenticationRequired", format!("no key for {did}: {e}"));
    let checked = checked.map_err(no_key)?;
    let forged = |()| unauthorized("BadJwtSignature", "jwt signature does not match jwt issuer");
    checked.map_err(forged)?;
    Ok(Called {
        iss: iss.into(),
        aud: aud.map(String::from),
    })
}

pub(crate) fn forbidden(message: &str) -> Error {
    Error::new(StatusCode::FORBIDDEN, "Forbidden", message)
}

/// A space's authority says credentials it issued are revoked: they read
/// no repo here until they would have lapsed anyway. The token is checked
/// first, then the input, then that its issuer, as written, is the
/// space's authority, and its audience an account here.
pub async fn notify_credentials_revoked(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Error> {
    let called = service_caller(&host, &headers, NOTIFY_REVOKED, |_| Ok(())).await?;
    let space = body["space"].as_str().unwrap_or_default();
    let space = SpaceRef::parse(space).map_err(|e| invalid(e.to_string()))?;
    let jtis: Option<Vec<String>> = body["credentials"].as_array().and_then(|c| {
        c.iter()
            .map(|j| j.as_str().filter(|j| !j.is_empty()).map(String::from))
            .collect()
    });
    let jtis = jtis
        .filter(|j| (1..=100).contains(&j.len()))
        .ok_or_else(|| invalid("credentials are 1 to 100 credentials' jti"))?;
    // A service of the authority's (`did#fragment`) is not the authority.
    if called.iss != space.authority {
        return Err(forbidden("revocation issuer is not the space authority"));
    }
    let aud = called.aud.as_deref().unwrap_or_default();
    let hosted = host.store.account(aud).map_err(internal)?;
    if !hosted.is_some_and(|a| a.did == aud) {
        return Err(forbidden("revocation audience is not a repo hosted here"));
    }
    let until = now() + CREDENTIAL_MAX_AGE + 2 * CLOCK_SKEW;
    host.store
        .revoke(&space.to_string(), &jtis, until as i64, now() as i64)
        .map_err(internal)?;
    Ok(Json(json!({})))
}
