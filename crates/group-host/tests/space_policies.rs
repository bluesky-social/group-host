//! A group keeps spaces under atproto's own policies, as any account on a
//! PDS does: a personalspace, which lets in the group alone; a
//! memberspace, which lets in the members on its list, and anyone if it
//! says so, and the apps it names; and a managedspace, whose managing app
//! is asked at each read and write. The policies are kept as given, their
//! defaults filled in, and published where they ask to be.

mod common;

use atproto::plc::{Op, Service};
use atproto::service_auth::{self, Claims};
use atproto::space_auth::{self, Kind, Make};
use atproto::{Curve, Keypair, Value, jose};
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::get;
use common::groups::*;
use common::members::{add_role_permission, membership};
use common::oauth::*;
use common::spaces::*;
use common::{Running, serve, start_reachable};
use group_host::authority::Access;
use group_host::group::{members_space, meta_space};
use group_host::repo::Write;
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

const FORUM: &str = "com.example.forum";
const PERSONAL: &str = "com.atproto.personalspace.policy";
const MEMBER: &str = "com.atproto.memberspace.policy";
const MANAGED: &str = "com.atproto.managedspace.policy";
const PUBLISHED: &str = "com.atproto.space.policy";
const MEMBER_RECORD: &str = "com.atproto.memberspace.member";
const AUTHORIZE: &str = "com.atproto.space.authorizeSpaceSync";

fn at(did: &str, skey: &str) -> String {
    format!("at:space/{did}/{FORUM}/{skey}")
}

/// A group Alice started, and Bob a plain member of it.
async fn group(h: &Running) -> (String, [Authority; 3]) {
    let [alice, bob, carol] = people(h).await;
    let did = start_group(
        h,
        &alice,
        json!({"handle": RIDERS, "displayName": "Riders"}),
    )
    .await;
    let member = create(
        &format!("{NS}.membership"),
        &bob.did,
        membership(&["member"]),
    );
    let members = members_space(&did);
    h.host.space_write(&did, &members, &[member]).await.unwrap();
    (did, [alice, bob, carol])
}

/// `nsid` as the group, by `who` with a group token for `space`.
async fn method(
    h: &Running,
    who: &Authority,
    did: &str,
    space: &str,
    nsid: &str,
    body: Json,
) -> Said {
    as_group(
        h,
        who,
        did,
        space,
        &format!("com.atproto.{nsid}"),
        Some(&body),
    )
    .await
}

/// Makes the group's space at `skey` under `policy`, as `who`.
async fn make(h: &Running, who: &Authority, did: &str, skey: &str, policy: Json) -> Said {
    let body = json!({"spaceType": FORUM, "skey": skey, "policy": policy});
    method(h, who, did, &at(did, skey), "space.createSpace", body).await
}

/// Puts `space` under `policy`, as `who`.
async fn update(h: &Running, who: &Authority, did: &str, space: &str, policy: Json) -> Said {
    let body = json!({"space": space, "policy": policy});
    method(h, who, did, space, "space.updateSpace", body).await
}

/// The policy `getSpace` answers for `space`, as `who`.
async fn kept(h: &Running, who: &Authority, did: &str, space: &str) -> Json {
    let nsid = format!("com.atproto.space.getSpace?space={space}");
    let said = as_group(h, who, did, space, &nsid, None).await;
    assert_eq!(said.status, 200, "{}", said.body);
    said.body["policy"].clone()
}

/// The members `listMembers` answers, `query` beside the space.
async fn members(h: &Running, who: &Authority, did: &str, space: &str, query: &str) -> Said {
    let nsid = format!("com.atproto.memberspace.listMembers?space={space}{query}");
    as_group(h, who, did, space, &nsid, None).await
}

fn record(h: &Running, did: &str, space: &str, collection: &str, rkey: &str) -> Option<Json> {
    h.host.group_record(did, space, collection, rkey).unwrap()
}

fn indexed(h: &Running, did: &str, space: &str) -> bool {
    let entries = h
        .host
        .group_records(did, &members_space(did), &format!("{NS}.space"));
    entries.unwrap().iter().any(|(_, e)| e["space"] == space)
}

/// The writers of `space` but the group.
fn writers(h: &Running, did: &str, space: &str) -> Vec<String> {
    let all = h.host.store.writers(space, None, 100).unwrap();
    all.into_iter()
        .map(|w| w.did)
        .filter(|w| w != did)
        .collect()
}

fn rev() -> String {
    atproto::tid::tid_from(now() * 1_000_000 + rand_micros(), 1)
}

fn rand_micros() -> u64 {
    jose::random(4).bytes().map(u64::from).sum::<u64>() % 1000
}

/// `who` tells the group, as its space's authority, of a write of theirs
/// in `space`.
async fn wrote(h: &Running, who: &Authority, did: &str, space: &str) -> (u16, Json) {
    let lxm = "com.atproto.space.notifyRepoUpdate";
    let claims = Claims::new(&who.did, did, Some(lxm), now(), 60);
    let token = service_auth::sign(&who.key, &claims);
    let body = json!({"space": space, "repo": who.did, "repoRev": rev(), "data": Value::Bytes(vec![1; 32]).to_json()});
    post(
        h,
        lxm,
        &body,
        &[("authorization", format!("Bearer {token}"))],
    )
    .await
}

/// A sync of `space` authorized for `who`, if anyone, and the app
/// `attestation` proves, if any.
async fn authorize(
    h: &Running,
    did: &str,
    space: &str,
    who: Option<&Authority>,
    attestation: Option<&str>,
) -> (u16, Json) {
    let key = Keypair::generate(Curve::P256).public().did_key();
    let mut body = json!({"space": space, "credentialKey": key});
    if let Some(who) = who {
        let aud = format!("{did}#atproto_pds");
        let make = Make {
            iss: &who.did,
            sub: space,
            aud: Some(&aud),
            ..Make::default()
        };
        body["delegationToken"] =
            json!(space_auth::create(Kind::Delegation, &make, &who.key, now()).unwrap());
    }
    if let Some(attestation) = attestation {
        body["clientAttestation"] = json!(attestation);
    }
    post(h, AUTHORIZE, &body, &[]).await
}

fn error(said: &(u16, Json)) -> (u16, &str) {
    (said.0, said.1["error"].as_str().unwrap_or_default())
}

#[tokio::test]
async fn spaces_are_kept_under_atprotos_policies_as_given() {
    let h = start_reachable(&[]).await;
    let (did, [alice, ..]) = group(&h).await;

    // Its defaults filled in, and what its lexicon does not define dropped;
    // in no index, and in the group's view with no policy, which describes
    // the host's own.
    let open = at(&did, "open");
    let said = make(
        &h,
        &alice,
        &did,
        "open",
        json!({"$type": MEMBER, "publicRead": true, "else": 1}),
    )
    .await;
    assert_eq!(said.body, json!({ "space": open }));
    let stored = json!({"$type": MEMBER, "publicRead": true, "publicWrite": false, "publishPolicy": false, "publishMembers": false});
    assert_eq!(kept(&h, &alice, &did, &open).await, stored);
    assert_eq!(record(&h, &did, &open, PUBLISHED, "self"), None);
    assert!(!indexed(&h, &did, &open));
    let shown = view(&h, &did, Some(&alice)).await;
    let spaces = shown["spaces"].as_array().unwrap();
    let entry = spaces.iter().find(|s| s["uri"] == open).unwrap();
    assert_eq!(entry, &json!({"uri": open, "spaceType": FORUM}));

    // The apps it names kept as given, none too; a personalspace as its
    // type alone; a managing app as named.
    let said = make(
        &h,
        &alice,
        &did,
        "apps",
        json!({"$type": MEMBER, "allowedApps": []}),
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let apps = kept(&h, &alice, &did, &at(&did, "apps")).await;
    assert_eq!(apps["allowedApps"], json!([]));
    make(
        &h,
        &alice,
        &did,
        "mine",
        json!({"$type": PERSONAL, "else": true}),
    )
    .await;
    assert_eq!(
        kept(&h, &alice, &did, &at(&did, "mine")).await,
        json!({ "$type": PERSONAL })
    );
    let plc = format!("did:plc:{}", "a".repeat(24));
    for (skey, app) in [
        ("plc", format!("{plc}#forum")),
        ("web", "did:web:app.example#a%2Fb~".into()),
        ("local", "did:web:localhost%3A2583#forum".into()),
    ] {
        let said = make(
            &h,
            &alice,
            &did,
            skey,
            json!({"$type": MANAGED, "managingApp": app}),
        )
        .await;
        assert_eq!(said.status, 200, "{}", said.body);
        let policy = kept(&h, &alice, &did, &at(&did, skey)).await;
        assert_eq!(
            policy,
            json!({"$type": MANAGED, "managingApp": app, "publishPolicy": false})
        );
    }

    // A policy of no kind it keeps; one its lexicon refuses; a managing
    // app that is no did#service.
    let managed = |app: &str| json!({"$type": MANAGED, "managingApp": app});
    let refused = [
        (json!({"$type": "com.example.policy"}), "UnsupportedPolicy"),
        (
            json!({"$type": MEMBER, "publicRead": "yes"}),
            "InvalidRequest",
        ),
        (json!({ "$type": MANAGED }), "InvalidRequest"),
        (managed("did:plc:abc#x"), "InvalidRequest"),
        (managed(&plc), "InvalidRequest"),
        (managed(&format!("{plc}#")), "InvalidRequest"),
        (managed(&format!("{plc}#a#b")), "InvalidRequest"),
        (managed(&format!("{plc}#a b")), "InvalidRequest"),
        (managed(&format!("{plc}#%4")), "InvalidRequest"),
        (managed("did:web:app.example:path#x"), "InvalidRequest"),
        (managed("did:web:app.example%3A443#x"), "InvalidRequest"),
        (managed("did:key:zQ3shx#x"), "InvalidRequest"),
    ];
    for (policy, error) in refused {
        let said = make(&h, &alice, &did, "no", policy.clone()).await;
        assert_eq!(said.error(), (400, error), "{policy}");
    }

    // Published where it asks to be, and taken back where it no longer
    // does.
    let shown = at(&did, "shown");
    make(
        &h,
        &alice,
        &did,
        "shown",
        json!({"$type": MEMBER, "publishPolicy": true}),
    )
    .await;
    let policy = kept(&h, &alice, &did, &shown).await;
    let published = record(&h, &did, &shown, PUBLISHED, "self");
    assert_eq!(
        published,
        Some(json!({"$type": PUBLISHED, "policy": policy}))
    );
    let said = update(&h, &alice, &did, &shown, json!({ "$type": MEMBER })).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(record(&h, &did, &shown, PUBLISHED, "self"), None);
    // Under the host's own again: published, and listed.
    let ours = json!({"$type": "org.atgrp.policy", "grants": []});
    update(&h, &alice, &did, &open, ours.clone()).await;
    assert!(indexed(&h, &did, &open));
    assert!(record(&h, &did, &open, PUBLISHED, "self").is_some());

    // The group's own two spaces stay under the host's own.
    let meta = meta_space(&did);
    let said = update(&h, &alice, &did, &meta, json!({ "$type": PERSONAL })).await;
    assert_eq!(said.error(), (400, "InvalidRequest"));
}

#[tokio::test]
async fn a_memberspace_lets_in_its_members() {
    let h = start_reachable(&[]).await;
    let (did, [alice, bob, carol]) = group(&h).await;
    let forum = at(&did, "self");
    let said = make(
        &h,
        &alice,
        &did,
        "self",
        json!({"$type": MEMBER, "publishMembers": true}),
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);

    // Bob reads and writes; Carol, given twice, as she was given last.
    let put = |members: Json| json!({ "space": forum, "members": members });
    let them = put(json!([
        {"did": carol.did, "read": true, "write": true},
        {"did": bob.did, "read": true, "write": true},
        {"did": carol.did, "read": true, "write": false},
    ]));
    let said = method(&h, &alice, &did, &forum, "memberspace.putMembers", them).await;
    assert_eq!((said.status, &said.body), (200, &Json::Null));
    let mut listed = vec![
        json!({"did": bob.did, "read": true, "write": true}),
        json!({"did": carol.did, "read": true, "write": false}),
    ];
    listed.sort_by(|a, b| a["did"].as_str().cmp(&b["did"].as_str()));
    let said = members(&h, &alice, &did, &forum, "").await;
    assert_eq!(
        said.body,
        json!({"members": listed, "cursor": listed[1]["did"]})
    );
    // A page at a time, after a member's DID.
    let said = members(&h, &alice, &did, &forum, "&limit=1").await;
    assert_eq!(
        said.body,
        json!({"members": [listed[0]], "cursor": listed[0]["did"]})
    );
    let after = listed[1]["did"].as_str().unwrap();
    let said = members(&h, &alice, &did, &forum, &format!("&cursor={after}")).await;
    assert_eq!(said.body, json!({ "members": [] }));
    let said = members(&h, &alice, &did, &forum, "&cursor=nobody").await;
    assert_eq!(said.error(), (400, "InvalidCursor"));
    // Each published, as the group's record there.
    let published = record(&h, &did, &forum, MEMBER_RECORD, &bob.did);
    assert_eq!(
        published,
        Some(json!({"$type": MEMBER_RECORD, "read": true, "write": true}))
    );

    // Bob's writes are tracked; Carol's, and those of anyone not on the
    // list, not.
    assert_eq!(wrote(&h, &bob, &did, &forum).await.0, 200);
    assert_eq!(writers(&h, &did, &forum), std::slice::from_ref(&bob.did));
    assert_eq!(
        error(&wrote(&h, &carol, &did, &forum).await),
        (403, "Forbidden")
    );
    assert_eq!(
        error(&wrote(&h, &alice, &did, &forum).await),
        (403, "Forbidden")
    );
    // Carol reads; Alice, not on the list, does not, nor anyone unnamed.
    let said = authorize(&h, &did, &forum, Some(&carol), None).await;
    assert_eq!(said.0, 200, "{}", said.1);
    let said = authorize(&h, &did, &forum, Some(&alice), None).await;
    assert_eq!(error(&said), (400, "SpaceNotFound"));
    let said = authorize(&h, &did, &forum, None, None).await;
    assert_eq!(error(&said), (400, "SpaceNotFound"));

    // The group's roles changing leave its writer set as the list says.
    let app = App::new("console");
    let token = app.token_for(&h, &alice, &did, &members_space(&did)).await;
    let collection = format!("{NS}.membership");
    let roles = membership(&["member"]);
    let said = app
        .put(
            &h,
            &token,
            &members_space(&did),
            &collection,
            &bob.did,
            roles,
        )
        .await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(writers(&h, &did, &forum), std::slice::from_ref(&bob.did));
    // Bob let write no more leaves the writer set.
    let them = put(json!([{"did": bob.did, "read": true, "write": false}]));
    method(&h, &alice, &did, &forum, "memberspace.putMembers", them).await;
    assert!(writers(&h, &did, &forum).is_empty());
    // Nobody writes the published members themselves.
    let body = json!({"repo": did, "space": forum, "collection": MEMBER_RECORD, "rkey": bob.did, "record": {"$type": MEMBER_RECORD, "read": true, "write": true}});
    let said = method(&h, &alice, &did, &forum, "space.putRecord", body).await;
    assert_eq!(said.error(), (400, "InvalidRequest"));

    // Anyone writing, if it says so, but a member it lets write no more.
    let anyone = json!({"$type": MEMBER, "publicWrite": true, "publishMembers": true});
    update(&h, &alice, &did, &forum, anyone).await;
    assert_eq!(wrote(&h, &alice, &did, &forum).await.0, 200);
    assert_eq!(
        error(&wrote(&h, &bob, &did, &forum).await),
        (403, "Forbidden")
    );
    // Taken off the list: out of the writer set and no longer published.
    // Someone never on it is left as they were.
    let gone = json!({"space": forum, "dids": [bob.did, alice.did, bob.did]});
    let said = method(&h, &alice, &did, &forum, "memberspace.removeMembers", gone).await;
    assert_eq!((said.status, &said.body), (200, &Json::Null));
    assert_eq!(record(&h, &did, &forum, MEMBER_RECORD, &bob.did), None);
    assert_eq!(writers(&h, &did, &forum), std::slice::from_ref(&alice.did));
    let said = members(&h, &alice, &did, &forum, "").await;
    assert_eq!(said.body["members"].as_array().unwrap().len(), 1);

    // Members no longer published are taken back; another type of policy
    // leaves them behind, for good.
    update(&h, &alice, &did, &forum, json!({ "$type": MEMBER })).await;
    assert_eq!(record(&h, &did, &forum, MEMBER_RECORD, &carol.did), None);
    update(
        &h,
        &alice,
        &did,
        &forum,
        json!({"$type": MEMBER, "publishMembers": true}),
    )
    .await;
    assert!(record(&h, &did, &forum, MEMBER_RECORD, &carol.did).is_some());
    update(&h, &alice, &did, &forum, json!({ "$type": PERSONAL })).await;
    assert_eq!(record(&h, &did, &forum, MEMBER_RECORD, &carol.did), None);
    let said = members(&h, &alice, &did, &forum, "").await;
    assert_eq!(said.error(), (400, "PolicyMismatch"));
    update(&h, &alice, &did, &forum, json!({ "$type": MEMBER })).await;
    let said = members(&h, &alice, &did, &forum, "").await;
    assert_eq!(said.body, json!({ "members": [] }));

    // Not a memberspace; nor another account's space, which a token for
    // the group's does not reach; nor for a member who may not change it.
    let rides = at(&did, "rides");
    make(
        &h,
        &alice,
        &did,
        "rides",
        json!({"$type": "org.atgrp.policy", "grants": []}),
    )
    .await;
    let them = json!({ "space": rides, "members": [] });
    let said = method(&h, &alice, &did, &rides, "memberspace.putMembers", them).await;
    assert_eq!(said.error(), (400, "PolicyMismatch"));
    let theirs = at(&carol.did, "self");
    let them = json!({ "space": theirs, "members": [] });
    let said = method(
        &h,
        &alice,
        &did,
        &forum,
        "memberspace.removeMembers",
        json!({"space": theirs, "dids": []}),
    )
    .await;
    assert_eq!(said.error(), (403, "ScopeMissing"));
    let said = method(&h, &alice, &did, &forum, "memberspace.putMembers", them).await;
    assert_eq!(said.error(), (403, "ScopeMissing"));
    let said = method(
        &h,
        &bob,
        &did,
        &forum,
        "memberspace.putMembers",
        put(json!([])),
    )
    .await;
    assert_eq!(said.status, 403, "{}", said.body);
    let said = members(&h, &bob, &did, &forum, "").await;
    assert_eq!(said.status, 403, "{}", said.body);

    // A token for another space changes and lists none of this one's.
    let app = App::new("console");
    let elsewhere = app.token_for(&h, &alice, &did, &members_space(&did)).await;
    let nsid = "com.atproto.memberspace.putMembers";
    let said = app.call(&h, nsid, &elsewhere, Some(&put(json!([])))).await;
    assert_eq!(said.error(), (403, "ScopeMissing"));
    let listing = format!("com.atproto.memberspace.listMembers?space={forum}");
    let said = app.call(&h, &listing, &elsewhere, None).await;
    assert_eq!(said.error(), (403, "ScopeMissing"));
    // Alice no longer an admin, her token does neither.
    let token = app.token_for(&h, &alice, &did, &forum).await;
    let demoted = Write::Update {
        collection: format!("{NS}.membership"),
        rkey: alice.did.clone(),
        value: membership(&["member"]),
    };
    h.host
        .space_write(&did, &members_space(&did), &[demoted])
        .await
        .unwrap();
    let said = app.call(&h, nsid, &token, Some(&put(json!([])))).await;
    assert_eq!(said.error(), (403, "NotAuthorized"));
    let said = app.call(&h, &listing, &token, None).await;
    assert_eq!(said.error(), (403, "NotAuthorized"));
}

#[tokio::test]
async fn the_space_methods_refuse_as_atproto_refuses() {
    let h = start_reachable(&[]).await;
    let (did, [alice, _, carol]) = group(&h).await;
    let forum = at(&did, "self");
    make(&h, &alice, &did, "self", json!({ "$type": MEMBER })).await;
    // An explicit role grant lets the session's scope reach every authority.
    let permission = format!("space:{FORUM}?authority=*&manage=create&manage=update&manage=delete");
    add_role_permission(&h, &did, "admin", &permission).await;
    let scope = format!("atproto {permission}");
    let app = App::loopback(&scope);
    let signed = app.sign_in(&h, &alice, &did).await;
    let token = signed["access_token"].as_str().unwrap();

    // Another account's space is not the group's to read or change.
    let theirs = at(&carol.did, "self");
    let unsupported = json!({"$type": "com.example.policy"});
    let asked = [
        (format!("com.atproto.space.getSpace?space={theirs}"), None),
        (
            format!("com.atproto.memberspace.listMembers?space={theirs}"),
            None,
        ),
        (
            format!("com.atproto.space.exportSpaceMeta?space={theirs}"),
            None,
        ),
        (
            "com.atproto.space.updateSpace".into(),
            Some(json!({"space": theirs, "policy": unsupported})),
        ),
        (
            "com.atproto.memberspace.putMembers".into(),
            Some(json!({"space": theirs, "members": []})),
        ),
        (
            "com.atproto.memberspace.removeMembers".into(),
            Some(json!({"space": theirs, "dids": []})),
        ),
        (
            "com.atproto.space.removeWriter".into(),
            Some(json!({"space": theirs, "repo": carol.did})),
        ),
        (
            "com.atproto.space.deleteSpace".into(),
            Some(json!({ "space": theirs })),
        ),
    ];
    for (nsid, body) in &asked {
        let said = app.call(&h, nsid, token, body.as_ref()).await;
        assert_eq!(said.error(), (400, "NotAuthorized"), "{nsid}");
    }

    // A space never made: the policy asked for is read first.
    let none = at(&did, "none");
    for (policy, refused) in [
        (unsupported, "UnsupportedPolicy"),
        (
            json!({"$type": MANAGED, "managingApp": "x"}),
            "InvalidRequest",
        ),
        (json!({ "$type": PERSONAL }), "SpaceNotFound"),
    ] {
        let body = json!({"space": none, "policy": policy});
        let nsid = "com.atproto.space.updateSpace";
        let said = app.call(&h, nsid, token, Some(&body)).await;
        assert_eq!(said.error(), (400, refused), "{policy}");
    }
    // A writer that is no DID.
    let body = json!({"space": forum, "repo": "bob"});
    let said = app
        .call(&h, "com.atproto.space.removeWriter", token, Some(&body))
        .await;
    assert_eq!(said.error(), (400, "InvalidRequest"));
    // Who asks a query is checked before what they asked, as the
    // reference checks its caller first: no one, asking for no space, is
    // refused for who asks.
    for nsid in [
        "space.getSpace",
        "memberspace.listMembers",
        "space.exportSpaceMeta",
        "space.getDelegationToken",
    ] {
        let url = format!("{}/xrpc/com.atproto.{nsid}?space=nope", h.url);
        let said = app.said(h.http.get(url)).await;
        assert_eq!(said.error(), (401, "AuthMissing"), "{nsid}");
        let url = format!("{}/xrpc/com.atproto.{nsid}?space={forum}", h.url);
        let said = app.said(h.http.get(url)).await;
        assert_eq!(said.error(), (401, "AuthMissing"), "{nsid}");
    }
}

/// The revision of the group's repo in `space`.
fn head(h: &Running, did: &str, space: &str) -> String {
    let head = h.host.store.space_head(did, space).unwrap();
    head.unwrap().rev
}

/// The paths each commit of the group's repo in `space` after `rev`
/// wrote, by revision.
fn commits(h: &Running, did: &str, space: &str, rev: &str) -> BTreeMap<String, Vec<String>> {
    let (ops, _) = h
        .host
        .store
        .space_ops(did, space, (rev, i64::MAX), 100)
        .unwrap();
    let mut commits = BTreeMap::<String, Vec<String>>::new();
    for op in ops {
        let path = format!("{}/{}", op.collection, op.rkey);
        commits.entry(op.rev).or_default().push(path);
    }
    commits
}

#[tokio::test]
async fn a_published_space_set_as_it_is_is_published_again() {
    let h = start_reachable(&[]).await;
    let (did, [alice, bob, _]) = group(&h).await;
    let forum = at(&did, "self");
    let policy = json!({"$type": MEMBER, "publishPolicy": true, "publishMembers": true});
    make(&h, &alice, &did, "self", policy.clone()).await;
    // A did:web member, published under its DID with its port's colon
    // unescaped, as a record key holds it.
    let web = "did:web:localhost%3A2583";
    let them = json!({"space": forum, "members": [
        {"did": bob.did, "read": true, "write": false},
        {"did": web, "read": true, "write": true},
    ]});
    let nsid = "memberspace.putMembers";
    method(&h, &alice, &did, &forum, nsid, them.clone()).await;
    let published = record(&h, &did, &forum, MEMBER_RECORD, "did:web:localhost:2583");
    assert_eq!(
        published,
        Some(json!({"$type": MEMBER_RECORD, "read": true, "write": true}))
    );

    // The same members again: each published again, in one commit.
    let before = head(&h, &did, &forum);
    let said = method(&h, &alice, &did, &forum, nsid, them).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let made: Vec<Vec<String>> = commits(&h, &did, &forum, &before).into_values().collect();
    let mut paths = vec![
        format!("{MEMBER_RECORD}/{}", bob.did),
        format!("{MEMBER_RECORD}/did:web:localhost:2583"),
    ];
    paths.sort();
    assert_eq!(made, [paths]);
    // No members: nothing to publish, and no commit.
    let before = head(&h, &did, &forum);
    let none = json!({"space": forum, "members": []});
    method(&h, &alice, &did, &forum, nsid, none).await;
    assert_eq!(head(&h, &did, &forum), before);
    // The same policy again: published again.
    let said = update(&h, &alice, &did, &forum, policy).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let made: Vec<Vec<String>> = commits(&h, &did, &forum, &before).into_values().collect();
    assert_eq!(made, [[format!("{PUBLISHED}/self")]]);

    // Publishing neither: the policy and members taken back in one
    // commit; set so again, nothing to publish, and no commit.
    let before = head(&h, &did, &forum);
    let quiet = json!({ "$type": MEMBER });
    update(&h, &alice, &did, &forum, quiet.clone()).await;
    let made = commits(&h, &did, &forum, &before);
    assert_eq!(made.len(), 1);
    assert_eq!(made.into_values().next().unwrap().len(), 3);
    let before = head(&h, &did, &forum);
    update(&h, &alice, &did, &forum, quiet).await;
    assert_eq!(head(&h, &did, &forum), before);
}

// Client metadata and keys, served by name.

type Docs = Arc<Mutex<HashMap<String, (u16, String)>>>;

async fn doc(State(docs): State<Docs>, Path(name): Path<String>) -> (StatusCode, String) {
    let found = docs.lock().unwrap().get(&name).cloned();
    let (status, body) = found.unwrap_or((404, String::new()));
    (StatusCode::from_u16(status).unwrap(), body)
}

/// A server of documents by name: what it serves, and its URL.
async fn documents() -> (Docs, String) {
    let docs: Docs = Arc::default();
    let url = serve(
        Router::new()
            .route("/{name}", get(doc))
            .with_state(docs.clone()),
    )
    .await;
    (docs, url)
}

/// A client's metadata at `id`, its keys `keys` (a JWKS) or at `jwks_uri`.
fn client(id: &str, keys: Json) -> Json {
    let mut metadata = json!({
        "client_id": id,
        "client_name": "Forum",
        "redirect_uris": [WEB_REDIRECT],
        "scope": "atproto",
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "private_key_jwt",
        "token_endpoint_auth_signing_alg": "ES256",
        "application_type": "web",
        "dpop_bound_access_tokens": true,
    });
    match keys.as_str() {
        Some(uri) => metadata["jwks_uri"] = json!(uri),
        None => metadata["jwks"] = keys,
    }
    metadata
}

fn jwks(key: &Keypair) -> Json {
    let mut jwk = jose::jwk(&key.public());
    jwk["kid"] = json!("k1");
    json!({ "keys": [jwk] })
}

/// An attestation by `key` that the reader is `id`, for `authority`'s
/// spaces, as `change` changes its claims and header.
fn attestation(
    id: &str,
    authority: &str,
    key: &Keypair,
    change: impl Fn(&mut Json, &mut Json),
) -> String {
    let mut header = json!({"typ": "atproto-client-attestation+jwt", "kid": "k1"});
    let mut claims = json!({"iss": id, "sub": id, "aud": format!("{authority}#atproto_pds"), "jti": jose::random(12), "exp": now() + 60});
    change(&mut header, &mut claims);
    jose::sign(key, &header, &claims)
}

#[tokio::test]
async fn a_space_lets_in_the_apps_it_names() {
    let h = start_reachable(&[]).await;
    let (did, [alice, bob, carol]) = group(&h).await;
    let (docs, url) = documents().await;
    let key = Keypair::generate(Curve::P256);
    let (named, by_uri, other) = (
        format!("{url}/named"),
        format!("{url}/by-uri"),
        format!("{url}/other"),
    );
    let keys = format!("{url}/keys");
    let served = [
        (&named, client(&named, jwks(&key))),
        (&by_uri, client(&by_uri, json!(keys))),
        (&other, client(&other, jwks(&key))),
    ];
    for (id, metadata) in served {
        let name = id.rsplit('/').next().unwrap().to_string();
        docs.lock()
            .unwrap()
            .insert(name, (200, metadata.to_string()));
    }
    docs.lock()
        .unwrap()
        .insert("keys".into(), (200, jwks(&key).to_string()));
    let apps = at(&did, "apps");
    make(
        &h,
        &alice,
        &did,
        "apps",
        json!({"$type": MEMBER, "allowedApps": [named, by_uri]}),
    )
    .await;
    let bob_reads =
        json!({"space": apps, "members": [{"did": bob.did, "read": true, "write": false}]});
    method(&h, &alice, &did, &apps, "memberspace.putMembers", bob_reads).await;
    let attest = |id: &str| attestation(id, &did, &key, |_, _| {});

    // Bob reads in an app it names, proved by its own key or one at its
    // keys' address; in another app, or none, he does not. An empty
    // attestation is none.
    let said = authorize(&h, &did, &apps, Some(&bob), Some(&attest(&named))).await;
    assert_eq!(said.0, 200, "{}", said.1);
    let said = authorize(&h, &did, &apps, Some(&bob), Some(&attest(&by_uri))).await;
    assert_eq!(said.0, 200, "{}", said.1);
    for attested in [Some(attest(&other)), None, Some(String::new())] {
        let said = authorize(&h, &did, &apps, Some(&bob), attested.as_deref()).await;
        assert_eq!(error(&said), (400, "AppNotAuthorized"));
    }
    // Carol, not a member, is refused first, as if there were no space.
    let said = authorize(&h, &did, &apps, Some(&carol), Some(&attest(&named))).await;
    assert_eq!(error(&said), (400, "SpaceNotFound"));

    // An attestation that is none, not for this host, lapsed or lasting
    // past the hour, not the client's own, of a client that cannot be read,
    // signed by another key, or taken before.
    let other_key = Keypair::generate(Curve::P256);
    let used = attest(&named);
    authorize(&h, &did, &apps, Some(&bob), Some(&used)).await;
    let faults = [
        "no.jwt".to_string(),
        attestation(&named, &did, &key, |h, _| h["typ"] = json!("JWT")),
        attestation(&named, &did, &key, |_, c| c["aud"] = json!(did)),
        attestation(&named, &did, &key, |_, c| c["exp"] = json!(now() - 10)),
        attestation(&named, &did, &key, |_, c| c["exp"] = json!(now() + 7200)),
        attestation(&named, &did, &key, |_, c| c["sub"] = json!(other)),
        attestation(&format!("{url}/missing"), &did, &key, |_, _| {}),
        attestation(&named, &did, &other_key, |_, _| {}),
        used,
    ];
    for fault in faults {
        let said = authorize(&h, &did, &apps, Some(&bob), Some(&fault)).await;
        assert_eq!(error(&said), (400, "InvalidClientAttestation"), "{fault}");
    }
    // A client whose keys cannot be read.
    let lost = format!("{url}/lost");
    let metadata = client(&lost, json!(format!("{url}/lost-keys")));
    docs.lock()
        .unwrap()
        .insert("lost".into(), (200, metadata.to_string()));
    let said = authorize(&h, &did, &apps, Some(&bob), Some(&attest(&lost))).await;
    assert_eq!(error(&said), (400, "InvalidClientAttestation"));

    // An app signed in as the group, for an admin who reads it as the
    // group's roles reach, reads it too, in an app it names.
    let nsid = format!("com.atproto.space.getDelegationToken?space={apps}");
    let said = as_group(&h, &alice, &did, &apps, &nsid, None).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let token = said.body["token"].as_str().unwrap();
    let key_did = Keypair::generate(Curve::P256).public().did_key();
    let body = json!({"space": apps, "credentialKey": key_did, "delegationToken": token, "clientAttestation": attest(&named)});
    let said = post(&h, AUTHORIZE, &body, &[]).await;
    assert_eq!(said.0, 200, "{}", said.1);

    // A personalspace lets in nobody but the group.
    let mine = at(&did, "mine");
    make(&h, &alice, &did, "mine", json!({ "$type": PERSONAL })).await;
    let said = authorize(&h, &did, &mine, Some(&bob), None).await;
    assert_eq!(error(&said), (400, "SpaceNotFound"));
    assert_eq!(
        error(&wrote(&h, &bob, &did, &mine).await),
        (403, "Forbidden")
    );
}

// A managing app: a DID of its own, its `#forum` service here, answering
// checkAccess from a table by the repo asked of ("" for none), as JSON
// unless told another type, and keeping each request it had.

#[derive(Default)]
struct Manager {
    answers: Mutex<HashMap<String, (u16, String, &'static str)>>,
    asked: Mutex<Vec<(HashMap<String, String>, String)>>,
}

impl Manager {
    fn answer(&self, repo: &str, status: u16, body: Json) {
        self.answer_as(repo, status, body, "application/json");
    }

    fn answer_as(&self, repo: &str, status: u16, body: Json, kind: &'static str) {
        let mut answers = self.answers.lock().unwrap();
        answers.insert(repo.into(), (status, body.to_string(), kind));
    }

    fn last(&self) -> (HashMap<String, String>, Json) {
        let (params, auth) = self.asked.lock().unwrap().last().cloned().unwrap();
        let token = auth.strip_prefix("Bearer ").unwrap();
        (params, jose::parts(token).unwrap().1)
    }
}

async fn check_access(
    State(app): State<Arc<Manager>>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> (StatusCode, [(header::HeaderName, &'static str); 1], String) {
    let auth = headers
        .get("authorization")
        .map(|v| v.to_str().unwrap().to_string());
    app.asked
        .lock()
        .unwrap()
        .push((params.clone(), auth.unwrap_or_default()));
    let repo = params.get("repo").cloned().unwrap_or_default();
    let found = app.answers.lock().unwrap().get(&repo).cloned();
    let (status, body, kind) = found.unwrap_or((500, String::new(), "application/json"));
    let status = StatusCode::from_u16(status).unwrap();
    (status, [(header::CONTENT_TYPE, kind)], body)
}

/// The managing app, served, and its `did#forum`.
async fn managing_app(h: &Running) -> (Arc<Manager>, String) {
    let app = Arc::new(Manager::default());
    let router = Router::new()
        .route(
            "/xrpc/com.atproto.managedspace.checkAccess",
            get(check_access),
        )
        .with_state(app.clone());
    let url = serve(router).await;
    let (key, rotation) = (
        Keypair::generate(Curve::K256),
        Keypair::generate(Curve::K256),
    );
    let mut op = Op::atproto(
        &key.public().did_key(),
        &[rotation.public().did_key()],
        "forum.test",
        &url,
    );
    // Asked at its origin, whatever path its endpoint names.
    let endpoint = format!("{url}/base?x=");
    op.services.insert(
        "forum".into(),
        Service {
            kind: "ForumApp".into(),
            endpoint,
        },
    );
    let genesis = op.sign(None, &rotation);
    let did = genesis.did();
    let res = h
        .http
        .post(format!("{}/{did}", plc_url(h)))
        .json(&genesis.to_json())
        .send()
        .await;
    assert!(res.unwrap().status().is_success());
    (app, format!("{did}#forum"))
}

#[tokio::test]
async fn a_managing_app_decides_who_reads_and_writes() {
    let h = start_reachable(&[]).await;
    let (did, [alice, bob, carol]) = group(&h).await;
    let (app, managing) = managing_app(&h).await;
    let forum = at(&did, "self");
    let said = make(
        &h,
        &alice,
        &did,
        "self",
        json!({"$type": MANAGED, "managingApp": managing}),
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);
    app.answer(
        &bob.did,
        200,
        json!({"read": true, "write": true, "else": 1}),
    );
    app.answer(&carol.did, 200, json!({"read": false, "write": false}));
    app.answer("", 200, json!({"read": true, "write": false}));

    // Bob reads, asked of by the group, for that method and that app.
    let said = authorize(&h, &did, &forum, Some(&bob), None).await;
    assert_eq!(said.0, 200, "{}", said.1);
    let (params, claims) = app.last();
    let asked = HashMap::from([
        ("space".to_string(), forum.clone()),
        ("repo".into(), bob.did.clone()),
    ]);
    assert_eq!(params, asked);
    assert_eq!(
        (&claims["iss"], &claims["aud"]),
        (&json!(did), &json!(managing))
    );
    assert_eq!(claims["lxm"], "com.atproto.managedspace.checkAccess");
    // Carol does not; anyone, unnamed, as the app answers for nobody.
    let said = authorize(&h, &did, &forum, Some(&carol), None).await;
    assert_eq!(error(&said), (400, "SpaceNotFound"));
    let said = authorize(&h, &did, &forum, None, None).await;
    assert_eq!(said.0, 200, "{}", said.1);
    assert_eq!(app.last().0.get("repo"), None);

    // Bob's writes are tracked, as the app says; Carol's not.
    assert_eq!(wrote(&h, &bob, &did, &forum).await.0, 200);
    assert_eq!(
        error(&wrote(&h, &carol, &did, &forum).await),
        (403, "Forbidden")
    );
    assert_eq!(writers(&h, &did, &forum), std::slice::from_ref(&bob.did));
    // Asked nothing where it cannot be, one it let write is a writer, and
    // nobody reads.
    let hosted = h.host.store.space(&forum).unwrap().unwrap();
    let may = |who: &str, access| h.host.may(&forum, &hosted, Some(who), access).unwrap();
    assert!(may(&bob.did, Access::Write) && !may(&carol.did, Access::Write));
    assert!(!may(&bob.did, Access::Read));

    // The app that does not answer, or answers as no app does, decides
    // nothing.
    app.answer(&alice.did, 500, json!({}));
    let said = authorize(&h, &did, &forum, Some(&alice), None).await;
    assert_eq!(error(&said), (502, "UpstreamFailure"));
    assert_eq!(
        error(&wrote(&h, &alice, &did, &forum).await),
        (502, "UpstreamFailure")
    );
    app.answer(&alice.did, 200, json!({ "read": true }));
    let said = authorize(&h, &did, &forum, Some(&alice), None).await;
    assert_eq!(error(&said), (502, "UpstreamFailure"));
    // Nor one answering JSON as something else; as JSON with a parameter,
    // it decides.
    let yes = json!({"read": true, "write": true});
    app.answer_as(&alice.did, 200, yes.clone(), "text/plain");
    let said = authorize(&h, &did, &forum, Some(&alice), None).await;
    assert_eq!(error(&said), (502, "UpstreamFailure"));
    app.answer_as(&alice.did, 200, yes, "Application/JSON; charset=utf-8");
    let said = authorize(&h, &did, &forum, Some(&alice), None).await;
    assert_eq!(said.0, 200, "{}", said.1);
    // Nor one whose document names no such service.
    let nowhere = managing.replace("#forum", "#nowhere");
    make(
        &h,
        &alice,
        &did,
        "nowhere",
        json!({"$type": MANAGED, "managingApp": nowhere}),
    )
    .await;
    let said = authorize(&h, &did, &at(&did, "nowhere"), Some(&bob), None).await;
    assert_eq!(error(&said), (502, "UpstreamFailure"));

    // The app a reader proves it is goes with the question.
    let (docs, url) = documents().await;
    let key = Keypair::generate(Curve::P256);
    let id = format!("{url}/reader");
    docs.lock()
        .unwrap()
        .insert("reader".into(), (200, client(&id, jwks(&key)).to_string()));
    let attested = attestation(&id, &did, &key, |_, _| {});
    let said = authorize(&h, &did, &forum, Some(&bob), Some(&attested)).await;
    assert_eq!(said.0, 200, "{}", said.1);
    assert_eq!(app.last().0.get("clientId"), Some(&id));
}
