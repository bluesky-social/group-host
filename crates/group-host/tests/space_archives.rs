//! A group's space carried out and back in as archives, through atproto's
//! own methods, as an account on a PDS carries one between hosts: its
//! state (`exportSpaceMeta`, `importSpaceMeta`), and the group's repo in
//! it (`importRepo`).

mod common;

use atproto::service_auth::{self, Claims};
use atproto::space::{Commit, LtHash, element, read_space_meta, star, write_star};
use atproto::{Cid, Value, drisl};
use common::groups::*;
use common::members::{add_role_permission, membership};
use common::oauth::*;
use common::spaces::*;
use common::{Running, start_reachable};
use group_host::group::{members_space, meta_space};
use group_host::repo::Write;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

const FORUM: &str = "com.example.forum";
const MEMBER: &str = "com.atproto.memberspace.policy";
const MANAGED: &str = "com.atproto.managedspace.policy";
const MEMBER_RECORD: &str = "com.atproto.memberspace.member";
const PUBLISHED: &str = "com.atproto.space.policy";
const STAR: &str = "application/vnd.dasl.star";

fn at(did: &str, skey: &str) -> String {
    format!("at:space/{did}/{FORUM}/{skey}")
}

/// A group Alice started, and Bob a plain member of it.
async fn group(h: &Running) -> (String, [Authority; 3]) {
    let [alice, bob, carol] = people(h).await;
    let body = json!({"handle": RIDERS, "displayName": "Riders"});
    let did = start_group(h, &alice, body).await;
    let member = create(
        &format!("{NS}.membership"),
        &bob.did,
        membership(&["member"]),
    );
    h.host
        .space_write(&did, &members_space(&did), &[member])
        .await
        .unwrap();
    (did, [alice, bob, carol])
}

/// Gives `who` `roles` in the group, as the host would.
async fn set_roles(h: &Running, did: &str, who: &Authority, roles: &[&str]) {
    let update = Write::Update {
        collection: format!("{NS}.membership"),
        rkey: who.did.clone(),
        value: membership(roles),
    };
    h.host
        .space_write(did, &members_space(did), &[update])
        .await
        .unwrap();
}

/// `nsid` asked of the host with `token`: as JSON (a POST), or none (a
/// GET), or bytes of `kind` (a POST). Its status, type and body.
async fn call(
    h: &Running,
    app: &App,
    token: &str,
    nsid: &str,
    body: Option<(&[u8], &str)>,
) -> (u16, String, Vec<u8>) {
    for _ in 0..2 {
        let url = format!("{}/xrpc/{nsid}", h.url);
        let (method, req) = match body {
            Some((bytes, kind)) => (
                "POST",
                h.http
                    .post(url)
                    .header("content-type", kind)
                    .body(bytes.to_vec()),
            ),
            None => ("GET", h.http.get(url)),
        };
        let req = req
            .header("authorization", format!("DPoP {token}"))
            .header("dpop", app.resource_proof(h, method, nsid, token));
        let res = req.send().await.unwrap();
        let status = res.status().as_u16();
        let headers = res.headers().clone();
        if let Some(nonce) = headers.get("dpop-nonce") {
            *app.nonce.lock().unwrap() = Some(nonce.to_str().unwrap().into());
        }
        let stale = headers
            .get("www-authenticate")
            .is_some_and(|v| v.to_str().unwrap().contains("use_dpop_nonce"));
        let kind = headers
            .get("content-type")
            .map(|v| v.to_str().unwrap().to_string());
        let bytes = res.bytes().await.unwrap().to_vec();
        if !stale {
            return (status, kind.unwrap_or_default(), bytes);
        }
    }
    panic!("no nonce taken")
}

fn error(said: &(u16, String, Vec<u8>)) -> (u16, String) {
    let body: Json = serde_json::from_slice(&said.2).unwrap_or_default();
    (
        said.0,
        body["error"].as_str().unwrap_or_default().to_string(),
    )
}

fn refused(code: &str) -> (u16, String) {
    (400, code.to_string())
}

/// A space meta archive of `space`: `policy`, its state, and no writers.
fn meta_archive(space: &str, policy: Json, state: &[(&str, Json)]) -> Vec<u8> {
    let value = |j: &Json| drisl::encode(&Value::from_json(j).unwrap());
    let Value::Map(meta) =
        Value::from_json(&json!({"$type": "atproto-space-meta", "ver": 1, "space": space}))
            .unwrap()
    else {
        panic!("a map")
    };
    let mut pairs = vec![(b"policy".to_vec(), value(&policy))];
    pairs.extend(state.iter().map(|(k, v)| (k.as_bytes().to_vec(), value(v))));
    write_star(
        &meta,
        pairs.iter().map(|(k, v)| (k.as_slice(), v.as_slice())),
    )
}

/// `did`'s repo in `space` as a STAR archive, of `records` by path: its
/// commit's digest theirs, or `data` in its place.
fn repo_archive(
    did: &str,
    space: &str,
    records: &[(&str, Json)],
    data: Option<[u8; 32]>,
) -> Vec<u8> {
    let records: BTreeMap<String, Vec<u8>> = records
        .iter()
        .map(|(p, r)| (p.to_string(), drisl::encode(&Value::from_json(r).unwrap())))
        .collect();
    let mut hash = LtHash::default();
    for (path, value) in &records {
        let (collection, rkey) = path.split_once('/').unwrap();
        hash.add(&element(collection, rkey, &Cid::of_cbor(value)));
    }
    let commit = Commit {
        repo: did.into(),
        space: space.into(),
        rev: "3lzaaaaaaaaad".into(),
        data: data.unwrap_or(hash.digest()),
    };
    star(&commit, &records)
}

fn note(text: &str) -> Json {
    json!({"$type": "com.example.post", "text": text, "createdAt": "2026-10-01T00:00:00Z"})
}

#[tokio::test]
async fn a_space_goes_out_and_comes_back_as_archives() {
    let h = start_reachable(&[]).await;
    let (did, [alice, bob, carol]) = group(&h).await;
    let forum = at(&did, "forum");
    let policy = json!({"$type": MEMBER, "publishPolicy": true, "publishMembers": false});
    let made = json!({"spaceType": FORUM, "skey": "forum", "policy": policy});
    let said = as_group(
        &h,
        &alice,
        &did,
        &forum,
        "com.atproto.space.createSpace",
        Some(&made),
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let members =
        json!({"space": forum, "members": [{"did": bob.did, "read": true, "write": true}]});
    as_group(
        &h,
        &alice,
        &did,
        &forum,
        "com.atproto.memberspace.putMembers",
        Some(&members),
    )
    .await;
    // Bob writes there; so does the group.
    let lxm = "com.atproto.space.notifyRepoUpdate";
    let claims = Claims::new(&bob.did, &did, Some(lxm), now(), 60);
    let auth = format!("Bearer {}", service_auth::sign(&bob.key, &claims));
    let wrote = json!({"space": forum, "repo": bob.did, "repoRev": atproto::tid::tid_from(now() * 1_000_000, 1), "data": Value::Bytes(vec![1; 32]).to_json()});
    assert_eq!(
        post(&h, lxm, &wrote, &[("authorization", auth)]).await.0,
        200
    );
    let put = json!({"repo": did, "space": forum, "collection": "com.example.post", "rkey": "1", "record": note("hello")});
    as_group(
        &h,
        &alice,
        &did,
        &forum,
        "com.atproto.space.putRecord",
        Some(&put),
    )
    .await;

    // An explicitly granted wildcard puts the authority checks on import to the test.
    let permission = format!("space:{FORUM}?authority=*&manage=create&manage=update&manage=delete");
    add_role_permission(&h, &did, "admin", &permission).await;
    let scope = format!(
        "atproto {permission} space:{FORUM}?collection=* space:{NS}.meta?manage=create&manage=update"
    );
    let app = App::loopback(&scope);
    let signed = app.sign_in(&h, &alice, &did).await;
    let token = signed["access_token"].as_str().unwrap();

    // Out: its policy, its members, and its writers, the group among them.
    let export = format!("com.atproto.space.exportSpaceMeta?space={forum}");
    let (status, kind, archive) = call(&h, &app, token, &export, None).await;
    assert_eq!((status, kind.as_str()), (200, STAR));
    let meta = read_space_meta(&archive).unwrap();
    let stored = json!({"$type": MEMBER, "publicRead": false, "publicWrite": false, "publishPolicy": true, "publishMembers": false});
    assert_eq!(Value::Map(meta.policy.clone()).to_json(), stored);
    let state: Vec<&String> = meta.policy_state.iter().map(|(k, _)| k).collect();
    assert_eq!(state, [&format!("{MEMBER_RECORD}/{}", bob.did)]);
    let mut writers: Vec<&str> = meta.writers.iter().map(|w| w.did.as_str()).collect();
    writers.sort();
    let mut both = [bob.did.as_str(), did.as_str()];
    both.sort();
    assert_eq!(writers, both);
    // One the group has taken down is no writer to who reads it.
    let rev = h.host.clock.next();
    let held = |held| h.host.store.hold_writer(&forum, &bob.did, held, &rev);
    held(true).unwrap();
    let (_, _, without) = call(&h, &app, token, &export, None).await;
    let meta = read_space_meta(&without).unwrap();
    let writers: Vec<&str> = meta.writers.iter().map(|w| w.did.as_str()).collect();
    assert_eq!(writers, [did.as_str()]);
    held(false).unwrap();

    // Gone, then back as it went: its members, and its writers.
    let gone = json!({ "space": forum });
    let said = as_group(
        &h,
        &alice,
        &did,
        &forum,
        "com.atproto.space.deleteSpace",
        Some(&gone),
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let import = "com.atproto.space.importSpaceMeta";
    let said = call(
        &h,
        &app,
        token,
        import,
        Some((&archive, &format!("{STAR}; charset=binary"))),
    )
    .await;
    assert_eq!((said.0, said.2.as_slice()), (200, &b""[..]));
    // Out again as it came in, each writer at the space's revision it was
    // kept at.
    let (_, _, again) = call(&h, &app, token, &export, None).await;
    assert_eq!(again, archive);
    let kept = h.host.store.space(&forum).unwrap().unwrap();
    assert_eq!(kept.policy, stored);
    assert_eq!(
        h.host.store.granted(&forum, &bob.did).unwrap(),
        Some((true, true))
    );
    let live = h.host.store.writers(&forum, None, 10).unwrap();
    assert_eq!(live.len(), 2);
    // Nothing published yet: its repo there comes next, the policy
    // published again with it.
    assert_eq!(
        h.host
            .group_record(&did, &forum, PUBLISHED, "self")
            .unwrap(),
        None
    );
    let repo = repo_archive(&did, &forum, &[("com.example.post/1", note("hello"))], None);
    let said = call(
        &h,
        &app,
        token,
        "com.atproto.space.importRepo",
        Some((&repo, STAR)),
    )
    .await;
    assert_eq!(said.0, 200, "{}", String::from_utf8_lossy(&said.2));
    let kept = h
        .host
        .group_record(&did, &forum, "com.example.post", "1")
        .unwrap();
    assert_eq!(kept, Some(note("hello")));
    let published = h
        .host
        .group_record(&did, &forum, PUBLISHED, "self")
        .unwrap();
    assert_eq!(
        published,
        Some(json!({"$type": PUBLISHED, "policy": stored}))
    );
    // Its log of changes starts over from the import: the policy published
    // again since, and nothing before.
    let ops = format!("com.atproto.space.listRepoOps?space={forum}&repo={did}");
    let (status, _, ops) = call(&h, &app, token, &ops, None).await;
    assert_eq!(status, 200);
    let ops: Json = serde_json::from_slice(&ops).unwrap();
    let paths: Vec<String> = ops["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|op| {
            format!(
                "{}/{}",
                op["collection"].as_str().unwrap(),
                op["rkey"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(paths, [format!("{PUBLISHED}/self")]);

    // Refused: not an archive, or not one; one of someone else's space or
    // the group's own two; one naming a space with a fragment, which the
    // archive's reader lets through but is no space; a policy of no kind the
    // host keeps, or of none, or one its lexicon refuses; a member that is
    // no DID, or no member. The policy is read before the members, and a
    // refusal keeps nothing.
    let theirs = at(&carol.did, "forum");
    let fresh = at(&did, "fresh");
    let fragment = |space: &str| format!("{space}#/x");
    let member = |key: &str, value: Json| (format!("{MEMBER_RECORD}/{key}"), value);
    let bob_member = || {
        member(
            &bob.did,
            json!({"$type": MEMBER_RECORD, "read": true, "write": true}),
        )
    };
    let archived = |policy: Json, state: &[(String, Json)]| {
        let state: Vec<(&str, Json)> = state.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        meta_archive(&fresh, policy, &state)
    };
    let app_with_no_fragment =
        json!({"$type": MANAGED, "managingApp": format!("did:plc:{}", "a".repeat(24))});
    let cases: Vec<(Vec<u8>, &str, (u16, String))> = vec![
        (
            archive.clone(),
            "application/json",
            refused("InvalidRequest"),
        ),
        (
            b"not an archive".to_vec(),
            STAR,
            refused("InvalidSpaceMeta"),
        ),
        (
            meta_archive(&theirs, stored.clone(), &[]),
            STAR,
            refused("NotAuthorized"),
        ),
        (
            meta_archive(&meta_space(&did), stored.clone(), &[]),
            STAR,
            refused("InvalidRequest"),
        ),
        (
            meta_archive(&fragment(&fresh), stored.clone(), &[]),
            STAR,
            refused("InvalidSpaceUri"),
        ),
        (
            archived(json!({"$type": "com.example.policy"}), &[]),
            STAR,
            refused("UnsupportedPolicy"),
        ),
        (
            archived(json!({ "publicRead": true }), &[]),
            STAR,
            refused("InvalidSpaceMeta"),
        ),
        (
            archived(json!({"$type": MEMBER, "publicRead": 1}), &[]),
            STAR,
            refused("InvalidSpaceMeta"),
        ),
        (
            archived(
                stored.clone(),
                &[member(
                    "nobody",
                    json!({"$type": MEMBER_RECORD, "read": true, "write": true}),
                )],
            ),
            STAR,
            refused("InvalidSpaceMeta"),
        ),
        (
            archived(
                stored.clone(),
                &[member(&bob.did, json!({"read": true, "write": true}))],
            ),
            STAR,
            refused("InvalidSpaceMeta"),
        ),
        (
            archived(
                json!({"$type": "com.example.policy"}),
                &[member("nobody", json!({}))],
            ),
            STAR,
            refused("UnsupportedPolicy"),
        ),
        (
            archived(app_with_no_fragment, &[bob_member()]),
            STAR,
            refused("InvalidRequest"),
        ),
    ];
    for (bytes, kind, wanted) in cases {
        assert_eq!(
            error(&call(&h, &app, token, import, Some((&bytes, kind))).await),
            wanted,
            "{kind}"
        );
    }
    assert!(h.host.store.space(&fresh).unwrap().is_none());
    assert!(h.host.store.space(&fragment(&fresh)).unwrap().is_none());
    let fine = archived(stored.clone(), &[bob_member()]);
    let said = call(&h, &app, token, import, Some((&fine, STAR))).await;
    assert_eq!(said.0, 200, "{}", String::from_utf8_lossy(&said.2));
    let import_repo = "com.atproto.space.importRepo";
    let other = at(&did, "other");
    let cases: Vec<(Vec<u8>, &str, (u16, String))> = vec![
        (repo.clone(), "application/json", refused("InvalidRequest")),
        (b"not an archive".to_vec(), STAR, refused("InvalidRepoFile")),
        (
            repo_archive(&carol.did, &forum, &[], None),
            STAR,
            refused("RepoMismatch"),
        ),
        // The repo is checked before its space, as the reference checks it.
        (
            repo_archive(&carol.did, &fragment(&forum), &[], None),
            STAR,
            refused("RepoMismatch"),
        ),
        (
            repo_archive(
                &did,
                &fragment(&forum),
                &[("com.example.post/1", note("hi"))],
                None,
            ),
            STAR,
            refused("InvalidSpaceUri"),
        ),
        // The group's own two spaces, which hold the group itself.
        (
            repo_archive(&did, &meta_space(&did), &[], None),
            STAR,
            refused("InvalidRequest"),
        ),
        (
            repo_archive(&did, &members_space(&did), &[], None),
            STAR,
            refused("InvalidRequest"),
        ),
        (
            repo_archive(&did, &other, &[], None),
            STAR,
            refused("SpaceNotFound"),
        ),
        (
            repo_archive(
                &did,
                &forum,
                &[("com.example.post/1", note("hi"))],
                Some([0; 32]),
            ),
            STAR,
            refused("InvalidRepoFile"),
        ),
    ];
    for (bytes, kind, wanted) in cases {
        assert_eq!(
            error(&call(&h, &app, token, import_repo, Some((&bytes, kind))).await),
            wanted,
            "{kind}"
        );
    }
    // None of those refused kept anything.
    let kept = h.host.group_record(&did, &forum, "com.example.post", "1");
    assert_eq!(kept.unwrap(), Some(note("hello")));
    let head = h.host.store.space_head(&did, &fragment(&forum)).unwrap();
    assert!(head.is_none());
    // An archive is read up to 5 MiB: one longer is too large, one of
    // exactly that read, and its bytes after the end refused.
    let mut big = repo.clone();
    big.resize(5 * 1024 * 1024 + 1, 0);
    let said = call(&h, &app, token, import_repo, Some((&big, STAR))).await;
    assert_eq!(error(&said), (413, "PayloadTooLarge".into()));
    big.pop();
    let said = call(&h, &app, token, import_repo, Some((&big, STAR))).await;
    assert_eq!(error(&said), refused("InvalidRepoFile"));
    // A token for another space reads and brings none of this one.
    let console = App::new("console");
    let elsewhere = console
        .token_for(&h, &alice, &did, &members_space(&did))
        .await;
    let said = call(&h, &console, &elsewhere, &export, None).await;
    assert_eq!(error(&said), (403, "ScopeMissing".into()));
    let said = call(&h, &console, &elsewhere, import, Some((&archive, STAR))).await;
    assert_eq!(error(&said), (403, "ScopeMissing".into()));
    let said = call(&h, &console, &elsewhere, import_repo, Some((&repo, STAR))).await;
    assert_eq!(error(&said), (403, "ScopeMissing".into()));
    let said = call(
        &h,
        &app,
        token,
        &format!("com.atproto.space.exportSpaceMeta?space={theirs}"),
        None,
    )
    .await;
    assert_eq!(error(&said), refused("NotAuthorized"));

    // Alice no longer an admin: her app reads it no more, and brings
    // nothing in.
    set_roles(&h, &did, &alice, &["member"]).await;
    assert_eq!(
        error(&call(&h, &app, token, &export, None).await),
        (403, "NotAuthorized".into())
    );
    let said = call(&h, &app, token, import, Some((&archive, STAR))).await;
    assert_eq!(error(&said), (403, "NotAuthorized".into()));
    let said = call(&h, &app, token, import_repo, Some((&repo, STAR))).await;
    assert_eq!(error(&said), (403, "NotAuthorized".into()));
}

#[tokio::test]
async fn brings_its_repo_in_another_accounts_space() {
    let h = start_reachable(&[]).await;
    let (did, [alice, _, carol]) = group(&h).await;
    let app = App::loopback(&format!("atproto space:{FORUM}?authority=*&collection=*"));
    let signed = app.sign_in(&h, &alice, &did).await;
    let token = signed["access_token"].as_str().unwrap();
    let import_repo = "com.atproto.space.importRepo";

    // Its repo in Carol's forum, a space this host does not keep: taken as
    // the archive has it, and no policy of the group's published there.
    let theirs = at(&carol.did, "forum");
    let repo = repo_archive(
        &did,
        &theirs,
        &[("com.example.post/1", note("hello"))],
        None,
    );
    let said = call(&h, &app, token, import_repo, Some((&repo, STAR))).await;
    assert_eq!(said.0, 200, "{}", String::from_utf8_lossy(&said.2));
    let kept = h.host.group_record(&did, &theirs, "com.example.post", "1");
    assert_eq!(kept.unwrap(), Some(note("hello")));
    let published = h.host.group_record(&did, &theirs, PUBLISHED, "self");
    assert_eq!(published.unwrap(), None);

    // Written to since, then its own archive brought back in: a commit of
    // its own, the records as they were, and its log starting over.
    let put = json!({"repo": did, "space": theirs, "collection": "com.example.post", "rkey": "2", "record": note("again")});
    let said = app
        .call(&h, "com.atproto.space.putRecord", token, Some(&put))
        .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let query = format!("space={theirs}&repo={did}");
    let get = format!("com.atproto.space.getRepo?{query}");
    let (status, kind, archive) = call(&h, &app, token, &get, None).await;
    assert_eq!((status, kind.as_str()), (200, STAR));
    let before = h.host.store.space_head(&did, &theirs).unwrap().unwrap();
    let said = call(&h, &app, token, import_repo, Some((&archive, STAR))).await;
    assert_eq!(said.0, 200, "{}", String::from_utf8_lossy(&said.2));
    let after = h.host.store.space_head(&did, &theirs).unwrap().unwrap();
    assert!(after.rev > before.rev);
    assert_eq!(after.state, before.state);
    let ops = format!("com.atproto.space.listRepoOps?{query}");
    let (status, _, ops) = call(&h, &app, token, &ops, None).await;
    assert_eq!(status, 200);
    let ops: Json = serde_json::from_slice(&ops).unwrap();
    assert_eq!(ops["ops"], json!([]));
    assert_eq!(ops["commit"]["rev"], json!(after.rev));
}
