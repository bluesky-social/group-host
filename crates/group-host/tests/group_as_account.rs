//! A group in an app built for accounts on a PDS: another app's
//! permission sets give it their spaces as far as its member's roles
//! reach; it writes its own repo in other accounts' spaces, and gets a
//! delegation to read them, for a member who may act as it anywhere; and
//! its own session reads its own repo in a space.

mod common;

use common::groups::*;
use common::members::membership;
use common::oauth::*;
use common::spaces::*;
use common::{Running, start_reachable};
use group_host::group::members_space;
use group_host::oauth_scope::concrete;
use group_host::permission_sets::Sets;
use group_host::repo::Write;
use reqwest::header::HeaderValue;
use serde_json::{Value as Json, json};
use std::sync::Arc;

const PREFERENCES: &str = "com.example.chat.preferences";
const THREAD: &str = "com.example.chat.thread";
const INCLUDE: &str = "include:com.example.chat.permissionAccount";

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

/// A chat app's permission set: its account's preferences space, made and
/// written; and messages written in threads anywhere.
fn chat_set() -> Json {
    json!({"defs": {"main": {
        "type": "permission-set",
        "permissions": [
            {"type": "permission", "resource": "space", "spaceType": PREFERENCES, "authority": "self", "skey": "self",
             "action": ["read", "create", "update", "delete"], "manage": ["create", "update"], "collection": ["com.example.chat.settings"]},
            {"type": "permission", "resource": "space", "spaceType": THREAD, "authority": "*",
             "action": ["read", "create", "update", "delete"], "collection": ["com.example.chat.message"]},
            {"type": "permission", "resource": "repo", "collection": ["com.example.chat.profile"]},
        ],
    }}})
}

fn roles(r: &[&str]) -> Vec<String> {
    r.iter().map(|r| r.to_string()).collect()
}

#[tokio::test]
async fn another_apps_set_gives_its_spaces_as_the_roles_reach() {
    let h = start_reachable(&[]).await;
    let (did, _) = group(&h).await;
    let sets: Sets = [(INCLUDE.to_string(), Arc::new(chat_set()))].into();
    let asked = roles(&["atproto", INCLUDE]);
    // An admin gets both parts of the preferences permission independently.
    let all = h
        .host
        .narrow(&did, &roles(&["admin", "member"]), &asked, &sets)
        .unwrap();
    assert_eq!(
        all,
        [
            "atproto".into(),
            format!("space:{PREFERENCES}?skey=self&collection=com.example.chat.settings"),
            format!("space:{PREFERENCES}?skey=self&manage=create&manage=update"),
            format!("space:{THREAD}?authority=*&collection=com.example.chat.message"),
            "repo:com.example.chat.profile".into(),
        ]
    );
    let scope = concrete(&all, &did, &sets);
    assert!(
        scope.contains(&format!("space:{THREAD}?authority=*")),
        "{scope}"
    );
    // A plain member, none of it.
    let none = h
        .host
        .narrow(&did, &roles(&["member"]), &asked, &sets)
        .unwrap();
    assert_eq!(none, ["atproto"]);
}

/// An admin's app signed in as the group, asking for `scope`.
async fn signed_in(h: &Running, who: &Authority, did: &str, scope: &str) -> (App, String) {
    let app = App::loopback(scope);
    let signed = app.sign_in(h, who, did).await;
    (app, signed["access_token"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn the_group_writes_and_reads_in_other_accounts_spaces() {
    let h = start_reachable(&[]).await;
    let (did, [alice, _, carol]) = group(&h).await;
    let scope = format!("atproto space:{THREAD}?authority=*&collection=com.example.chat.message");
    let (app, token) = signed_in(&h, &alice, &did, &scope).await;
    let theirs = format!("at:space/{}/{THREAD}/general", carol.did);

    // Its own message, in its own repo in Carol's thread, told to her.
    let message = json!({"$type": "com.example.chat.message", "text": "hi", "createdAt": "2026-12-01T00:00:00Z"});
    let body = json!({"repo": did, "space": theirs, "collection": "com.example.chat.message", "record": message});
    let said = app
        .call(&h, "com.atproto.space.createRecord", &token, Some(&body))
        .await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert!(h.host.store.space_head(&did, &theirs).unwrap().is_some());
    // Listed among the spaces it has a repo in.
    let listing = format!("com.atproto.space.listSpaces?spaceDid={}", carol.did);
    let said = app.call(&h, &listing, &token, None).await;
    assert_eq!(
        said.body["spaces"][0]["space"],
        json!(theirs),
        "{}",
        said.body
    );
    // A delegation to read it, for Carol's space host.
    let nsid = format!("com.atproto.space.getDelegationToken?space={theirs}");
    let said = app.call(&h, &nsid, &token, None).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let delegation = said.body["token"].as_str().unwrap();
    let claims = atproto::jose::parts(delegation).unwrap().1;
    assert_eq!(claims["aud"], json!(format!("{}#atproto_pds", carol.did)));
    // And its repo there read with its session.
    let read = format!("com.atproto.space.listRecords?space={theirs}&repo={did}");
    let said = app.call(&h, &read, &token, None).await;
    assert_eq!(said.body["records"][0]["value"], message, "{}", said.body);

    // Alice no longer able to act as the group anywhere: neither.
    let demoted = Write::Update {
        collection: format!("{NS}.membership"),
        rkey: alice.did.clone(),
        value: membership(&["member"]),
    };
    h.host
        .space_write(&did, &members_space(&did), &[demoted])
        .await
        .unwrap();
    let said = app
        .call(&h, "com.atproto.space.createRecord", &token, Some(&body))
        .await;
    assert_eq!(said.error(), (403, "Forbidden"));
    let said = app.call(&h, &nsid, &token, None).await;
    assert_eq!(said.error(), (403, "NotAuthorized"));
    let read = format!("com.atproto.space.listRecords?space={theirs}&repo={did}");
    let said = app.call(&h, &read, &token, None).await;
    assert_eq!(said.error(), (403, "NotAuthorized"));
}

#[tokio::test]
async fn the_groups_session_reads_its_own_repo_in_a_space() {
    let h = start_reachable(&[]).await;
    let (did, [alice, bob, carol]) = group(&h).await;
    let members = members_space(&did);
    let scope = format!("atproto space:{NS}.members?action=read");
    let (app, token) = signed_in(&h, &alice, &did, &scope).await;

    // Its records there, and one of them, with no MAC asked for.
    let query = format!("space={members}&repo={did}");
    let said = app
        .call(
            &h,
            &format!("com.atproto.space.listRecords?{query}"),
            &token,
            None,
        )
        .await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert!(!said.body["records"].as_array().unwrap().is_empty());
    let one = format!("com.atproto.space.getRecord?{query}&collection={NS}.role&rkey=admin");
    let said = app.call(&h, &one, &token, None).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(said.body["value"]["$type"], json!(format!("{NS}.role")));
    let latest = format!("com.atproto.space.getLatestCommit?{query}");
    let said = app.call(&h, &latest, &token, None).await;
    assert_eq!(said.body["commit"]["repo"], json!(did));
    assert!(
        said.headers["vary"]
            .to_str()
            .unwrap()
            .contains("accept-signature")
    );

    // An Accept-Signature that asks for no MAC, tagged otherwise or empty,
    // is answered with none; one that is no Dictionary is refused. Each
    // answer varies with it.
    let nsid = format!("com.atproto.space.getLatestCommit?{query}");
    let ask = |value: HeaderValue| {
        h.http
            .get(format!("{}/xrpc/{nsid}", h.url))
            .header("authorization", format!("DPoP {token}"))
            .header("dpop", app.resource_proof(&h, "GET", &nsid, &token))
            .header("accept-signature", value)
    };
    let token_tag = format!(
        "mac=(\"atproto-space-commit\";sf);keyid=\"{}\";tag=atproto-space-commit",
        carol.key.public().did_key()
    );
    for (value, status) in [
        (token_tag.as_bytes(), 200),
        (b"".as_slice(), 200),
        (b"((".as_slice(), 400),
        (b"mac=\xe9".as_slice(), 400),
    ] {
        let shown = String::from_utf8_lossy(value);
        let said = app.said(ask(HeaderValue::from_bytes(value).unwrap())).await;
        assert_eq!(said.status, status, "{shown}: {}", said.body);
        assert_eq!(said.headers.get("signature"), None, "{shown}");
        let vary = said.headers["vary"].to_str().unwrap();
        assert!(vary.contains("accept-signature"), "{shown}: {vary}");
        if status == 400 {
            assert_eq!(said.error(), (400, "InvalidSpaceMac"));
        }
    }

    // Not another account's repo; nor a space its scope does not read.
    let others = format!(
        "com.atproto.space.listRecords?space={members}&repo={}",
        carol.did
    );
    let said = app.call(&h, &others, &token, None).await;
    assert_eq!(said.error(), (400, "RepoNotFound"));
    let meta = format!("at:space/{did}/{NS}.meta/self");
    let elsewhere = format!("com.atproto.space.listRecords?space={meta}&repo={did}");
    let said = app.call(&h, &elsewhere, &token, None).await;
    assert_eq!(said.error(), (403, "ScopeMissing"));

    // Nor a space the member does not read: here one made, for admins
    // alone, after Bob's app was let read spaces of its type.
    let forum = "com.example.forum";
    let (app, token) = signed_in(
        &h,
        &bob,
        &did,
        &format!("atproto space:{forum}?action=read"),
    )
    .await;
    // Before it is made, there is nothing of the group's there to read.
    let never = format!("at:space/{did}/{forum}/staff");
    let one = format!(
        "com.atproto.space.getRecord?space={never}&repo={did}&collection={forum}.post&rkey=a"
    );
    let said = app.call(&h, &one, &token, None).await;
    assert_eq!(said.error(), (400, "RecordNotFound"), "{}", said.body);
    let ops = format!("com.atproto.space.listRepoOps?space={never}&repo={did}");
    let said = app.call(&h, &ops, &token, None).await;
    assert_eq!(said.error(), (400, "RepoNotFound"), "{}", said.body);
    let admins = json!({"$type": "org.atgrp.policy", "grants": [{"role": "admin", "read": true}]});
    let made = make_space(&h, &alice, &did, forum, "staff", admins).await;
    let read = format!("com.atproto.space.listRecords?space={made}&repo={did}");
    let said = app.call(&h, &read, &token, None).await;
    assert_eq!(said.error(), (403, "NotAuthorized"), "{}", said.body);
}
