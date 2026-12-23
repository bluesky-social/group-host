//! Acting as the group from the console with a group token, and seeing and
//! ending the grants that act as it, with what they did.

mod common;

use common::groups::*;
use common::members::Session;
use common::oauth::*;
use common::spaces::*;
use common::{Running, start};
use group_host::group::members_space;
use group_host::repo::{Asked, Write};
use serde_json::{Value as Json, json};

const CALENDAR: &str = "com.example.calendar";
const EVENT: &str = "com.example.event";
const LABEL: &str = "com.atproto.label.record";
const GET_GROUP_AUTH: &str = "org.atgrp.internal.getGroupAuth";

async fn membership(h: &Running, did: &str, who: &str, roles: &[&str]) {
    let value = json!({"$type": format!("{NS}.membership"), "roles": roles, "createdAt": "2026-11-03T00:00:00Z"});
    let write = Write::Create {
        collection: format!("{NS}.membership"),
        rkey: who.into(),
        value,
    };
    h.host
        .space_write_asked(
            did,
            &members_space(did),
            &[write],
            &Asked {
                put: true,
                ..Asked::default()
            },
        )
        .await
        .unwrap();
}

/// Riders, Alice's, with a calendar where members add events as the group
/// and admins write anything; Bob a member, Carol not one.
async fn group(h: &Running) -> (String, String, [Authority; 3]) {
    let [alice, bob, carol] = people(h).await;
    let did = start_group(
        h,
        &alice,
        json!({"handle": RIDERS, "displayName": "Riders"}),
    )
    .await;
    let policy = json!({"$type": "org.atgrp.policy", "grants": [
        {"role": "member", "read": true, "write": true, "permissions": [format!("space:{CALENDAR}?collection={EVENT}&action=create")]},
        {"role": "admin", "read": true, "write": true, "permissions": [format!("space:{CALENDAR}?collection=*")]},
    ]});
    // Made by the host directly, so that no token of Alice's shows below.
    let made = h
        .host
        .create_space(&did, CALENDAR, "rides", &policy)
        .unwrap();
    membership(h, &did, &bob.did, &["member"]).await;
    (did, made, [alice, bob, carol])
}

/// Asks for a group token as `who`, proved by `app`'s key, once more with
/// the nonce if asked.
async fn group_auth(h: &Running, app: &App, who: &Authority, body: &Json) -> Said {
    let send = || {
        let (k, v) = auth(h, who, GET_GROUP_AUTH);
        h.http
            .post(format!("{}/xrpc/{GET_GROUP_AUTH}", h.url))
            .json(body)
            .header(k, v)
            .header(
                "dpop",
                app.proof_with(h, "POST", &format!("/xrpc/{GET_GROUP_AUTH}"), |_| {}),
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

fn record(collection: &str) -> Json {
    json!({"$type": collection, "text": "ride", "createdAt": "2026-11-03T00:00:00Z"})
}

#[tokio::test]
async fn gives_a_member_a_token_for_what_their_roles_write_in_a_space() {
    let h = start(&[], false).await;
    let (did, calendar, [alice, bob, _]) = group(&h).await;
    let app = App::new("console");
    let said = group_auth(&h, &app, &bob, &json!({"group": did, "space": calendar})).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let body = &said.body;
    assert_eq!(body["did"], did.as_str());
    assert_eq!(body["pds"], "https://host.test");
    assert_eq!(body["collections"], json!([{"collection": EVENT}]));
    assert_eq!(body["repoCollections"], json!([]));
    let scope = body["scope"].as_str().unwrap();
    assert_eq!(
        scope,
        format!(
            "atproto space:{CALENDAR}?authority={did}&skey=rides&collection={EVENT}&action=read&action=create"
        )
    );
    assert!(body["expiresAt"].is_string());
    let token = body["accessJwt"].as_str().unwrap();

    // Bob's policy grant writes events in this calendar.
    let in_space =
        json!({"repo": did, "space": calendar, "collection": EVENT, "record": record(EVENT)});
    let said = app
        .call(&h, "com.atproto.space.createRecord", token, Some(&in_space))
        .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let in_repo = json!({"repo": did, "collection": EVENT, "record": record(EVENT)});
    let said = app
        .call(&h, "com.atproto.repo.createRecord", token, Some(&in_repo))
        .await;
    assert_eq!(said.error(), (403, "ScopeMissing"));
    let post = json!({"repo": did, "collection": "app.bsky.feed.post", "record": record("app.bsky.feed.post")});
    let said = app
        .call(&h, "com.atproto.repo.createRecord", token, Some(&post))
        .await;
    assert_eq!(said.error(), (403, "ScopeMissing"));

    // The shared upload needs a role grant, even with calendar writes.
    let upload = app.upload(&h, token, b"image".to_vec(), "image/png").await;
    assert_eq!(upload.error(), (403, "Forbidden"));
    let runs = Session::runs(&h, &alice, &did).await;
    let grant = json!({"$type": format!("{NS}.role"), "permissions": ["blob:image/png"]});
    let made = runs.put(&h, "role", "uploader", grant).await;
    assert_eq!(made.status, 200, "{}", made.body);
    membership(&h, &did, &bob.did, &["member", "uploader"]).await;
    let given = group_auth(&h, &app, &bob, &json!({"group": did, "space": calendar})).await;
    assert_eq!(given.status, 200, "{}", given.body);
    let token = given.body["accessJwt"].as_str().unwrap();
    let upload = app.upload(&h, token, b"image".to_vec(), "image/png").await;
    assert_eq!(upload.status, 200, "{}", upload.body);
    assert!(
        given.body["scope"]
            .as_str()
            .unwrap()
            .contains("blob:image/png")
    );

    // An admin's is for anything there, labels too, and any file.
    let said = group_auth(&h, &app, &alice, &json!({"group": did, "space": calendar})).await;
    assert_eq!(
        said.body["collections"],
        json!([{"collection": "*"}, {"collection": EVENT}])
    );
    assert_eq!(
        said.body["repoCollections"],
        json!([{"collection": "*"}, {"collection": EVENT}])
    );
    let scope = said.body["scope"].as_str().unwrap();
    assert!(scope.split(' ').any(|s| s == "blob:*/*"), "{scope}");
}

#[tokio::test]
async fn gives_a_member_a_token_for_the_members_space_as_the_group_grants_them() {
    let h = start(&[], false).await;
    let (did, _, [alice, bob, _]) = group(&h).await;
    let members = members_space(&did);
    let app = App::new("console");
    let said = group_auth(&h, &app, &alice, &json!({"group": did, "space": members})).await;
    assert_eq!(said.status, 200, "{}", said.body);
    // Labels, the labeler, roles, memberships and rules, kept there alone.
    let c = |n: &str| format!("{NS}.{n}");
    let mut names: Vec<Json> = ["labeler", "membership", "role", "rule"]
        .iter()
        .map(|n| json!({"collection": c(n)}))
        .collect();
    names.insert(0, json!({"collection": LABEL}));
    assert_eq!(said.body["collections"], json!(names));
    assert_eq!(said.body["repoCollections"], json!([]));
    let scope = said.body["scope"].as_str().unwrap();
    let at = format!("space:{NS}.members?authority={did}&skey=self");
    let all = "action=read&action=create&action=delete&action=update";
    assert!(
        scope.contains(&format!("{at}&collection={}&{all}", c("role"))),
        "{scope}"
    );
    assert!(!scope.contains("repo:"), "{scope}");
    let token = said.body["accessJwt"].as_str().unwrap();
    let role = json!({"$type": c("role"), "displayName": "Ride leader"});
    let body = json!({"repo": did, "space": members, "collection": c("role"), "rkey": "leader", "record": role});
    let said = app
        .call(&h, "com.atproto.space.putRecord", token, Some(&body))
        .await;
    assert_eq!(said.status, 200, "{}", said.body);
    // Bob made a member with it; the log says each write in its parts,
    // and whom a membership is about.
    let made =
        json!({"$type": c("membership"), "roles": ["member"], "createdAt": "2026-11-05T00:00:00Z"});
    let body = json!({"repo": did, "space": members, "collection": c("membership"), "rkey": bob.did, "record": made});
    let said = app
        .call(&h, "com.atproto.space.putRecord", token, Some(&body))
        .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let lxm = format!("{INTERNAL}.listGroupTokens");
    let (_, listed) = get(&h, &lxm, &format!("group={did}"), &[auth(&h, &alice, &lxm)]).await;
    let [membership, role] = [&listed["activity"][0], &listed["activity"][1]];
    assert_eq!(
        membership["write"],
        json!({"operation": membership["write"]["operation"], "collection": c("membership"), "rkey": bob.did, "space": members})
    );
    assert_eq!(membership["subject"]["did"], bob.did.as_str());
    assert_eq!(
        (
            &role["write"]["collection"],
            &role["write"]["rkey"],
            role.get("subject")
        ),
        (&json!(c("role")), &json!("leader"), None)
    );
    // What was not a write has no parts.
    let took = &listed["activity"][2];
    assert!(took["action"].as_str().unwrap().starts_with("took a token"));
    assert_eq!(took.get("write"), None);
    // A member the group grants nothing writes nothing there.
    let said = group_auth(&h, &app, &bob, &json!({"group": did, "space": members})).await;
    assert_eq!(said.error(), (403, "Forbidden"));
}

#[tokio::test]
async fn refuses_a_group_token_it_should_not_give() {
    let h = start(&[], false).await;
    let (did, calendar, [alice, _, carol]) = group(&h).await;
    let app = App::new("console");
    let ask = async |who: &Authority, body: Json| group_auth(&h, &app, who, &body).await;
    let refused = [
        (
            ask(&carol, json!({"group": did, "space": calendar})).await,
            (403, "Forbidden"),
        ),
        (
            ask(
                &alice,
                json!({"group": did, "space": format!("at:space/{}/{CALENDAR}/rides", alice.did)}),
            )
            .await,
            (400, "InvalidRequest"),
        ),
        (
            ask(
                &alice,
                json!({"group": did, "space": format!("at://{did}/space/{CALENDAR}/rides")}),
            )
            .await,
            (400, "InvalidRequest"),
        ),
        (
            ask(&alice, json!({"group": did, "space": "nonsense"})).await,
            (400, "InvalidRequest"),
        ),
        (
            ask(
                &alice,
                json!({"group": "did:plc:nothing", "space": calendar}),
            )
            .await,
            (400, "GroupNotFound"),
        ),
        (
            ask(&alice, json!({"space": calendar})).await,
            (400, "InvalidRequest"),
        ),
        (
            ask(&alice, json!({"group": did})).await,
            (400, "InvalidRequest"),
        ),
    ];
    for (said, error) in refused {
        assert_eq!(said.error(), error, "{}", said.body);
    }
    // Without a proof, or service auth.
    let (k, v) = auth(&h, &alice, GET_GROUP_AUTH);
    let bare = h
        .http
        .post(format!("{}/xrpc/{GET_GROUP_AUTH}", h.url))
        .json(&json!({"group": did, "space": calendar}));
    assert_eq!(
        app.said(bare.header(k, v)).await.error(),
        (401, "invalid_dpop_proof")
    );
    let said = app
        .said(
            h.http
                .post(format!("{}/xrpc/{GET_GROUP_AUTH}", h.url))
                .json(&json!({"group": did, "space": calendar})),
        )
        .await;
    assert_eq!(said.error(), (401, "AuthMissing"));
    // Nor while the group is switched off.
    let lxm = format!("{INTERNAL}.deactivateGroup");
    post(&h, &lxm, &json!({"group": did}), &[auth(&h, &alice, &lxm)]).await;
    let said = ask(&alice, json!({"group": did, "space": calendar})).await;
    assert_eq!(said.error(), (400, "RepoDeactivated"));
}

#[tokio::test]
async fn shows_its_configurers_who_acts_as_the_group_and_lets_them_end_it() {
    let h = start(&[], false).await;
    let (did, calendar, [alice, bob, _]) = group(&h).await;
    let app = App::loopback("atproto repo:app.bsky.feed.post");
    let tokens = app.sign_in(&h, &alice, &did).await;
    let token = tokens["access_token"].as_str().unwrap();
    let write = json!({"repo": did, "collection": "app.bsky.feed.post", "rkey": "one", "record": record("app.bsky.feed.post")});
    assert_eq!(
        app.call(&h, "com.atproto.repo.createRecord", token, Some(&write))
            .await
            .status,
        200
    );
    let console = App::new("console");
    let given = group_auth(
        &h,
        &console,
        &bob,
        &json!({"group": did, "space": calendar}),
    )
    .await;
    assert_eq!(given.status, 200, "{}", given.body);

    let lxm = format!("{INTERNAL}.listGroupTokens");
    let list = async |who: &Authority, group: &str| {
        get(&h, &lxm, &format!("group={group}"), &[auth(&h, who, &lxm)]).await
    };
    let (status, listed) = list(&alice, &did).await;
    assert_eq!(status, 200, "{listed}");
    let sessions = listed["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    let oauth = sessions.iter().find(|s| s["source"] == "oauth").unwrap();
    assert_eq!(oauth["clientId"], app.id.as_str());
    assert_eq!(oauth["member"], alice.did.as_str());
    // Each names whom by their handle, where it can be read.
    assert_eq!(oauth["actor"]["did"], alice.did.as_str());
    assert_eq!(oauth["scope"], "atproto repo:app.bsky.feed.post");
    assert!(oauth["lastUsedAt"].is_string() && oauth["grantedAt"].is_string());
    let groups = sessions
        .iter()
        .find(|s| s["source"] == "getGroupAuth")
        .unwrap();
    assert_eq!(groups["member"], bob.did.as_str());
    assert_eq!(groups.get("lastUsedAt"), None);
    let actions: Vec<&str> = listed["activity"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["action"].as_str().unwrap())
        .collect();
    assert_eq!(
        actions,
        [
            format!("took a token for {calendar}"),
            "created app.bsky.feed.post/one".to_string(),
            format!("signed in {}", app.id),
        ]
    );
    assert_eq!(listed["activity"][1]["clientId"], app.id.as_str());
    assert_eq!(listed["activity"][1]["actor"]["did"], alice.did.as_str());

    // Only for its configurers.
    assert_eq!(list(&bob, &did).await.0, 403);
    assert_eq!(list(&alice, "did:plc:nothing").await.0, 400);

    let lxm = format!("{INTERNAL}.revokeGroupToken");
    let revoke =
        async |who: &Authority, body: Json| post(&h, &lxm, &body, &[auth(&h, who, &lxm)]).await;
    let id = oauth["tokenId"].as_str().unwrap();
    assert_eq!(
        revoke(&bob, json!({"group": did, "tokenId": id})).await.0,
        403
    );
    assert_eq!(revoke(&alice, json!({"group": did})).await.0, 400);
    assert_eq!(revoke(&alice, json!({"tokenId": id})).await.0, 400);
    assert_eq!(
        revoke(&alice, json!({"group": did, "tokenId": "tok-nothing"}))
            .await
            .1["error"],
        "NotFound"
    );
    let (status, done) = revoke(&alice, json!({"group": did, "tokenId": id})).await;
    assert_eq!(status, 200, "{done}");
    assert_eq!(
        app.call(&h, "com.atproto.repo.createRecord", token, Some(&write))
            .await
            .error(),
        (401, "invalid_token")
    );
    let (_, listed) = list(&alice, &did).await;
    assert_eq!(listed["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(
        listed["activity"][0]["action"],
        format!("revoked {}'s grant to {}", alice.did, app.id)
    );

    // Not another group's.
    let other = start_group(
        &h,
        &alice,
        json!({"handle": "hikers.groups.test", "displayName": "Hikers"}),
    )
    .await;
    let theirs = groups["tokenId"].as_str().unwrap();
    let said = revoke(&alice, json!({"group": other, "tokenId": theirs})).await;
    assert_eq!(said.1["error"], "NotFound");
}

#[tokio::test]
async fn publishes_only_while_the_members_role_grants_public_repo_writes() {
    let h = start(&[], false).await;
    let (did, calendar, [_, bob, _]) = group(&h).await;
    let policy = json!({
        "$type": format!("{NS}.policy"),
        "grants": [{"role": "member", "read": true, "permissions": [format!("space:{CALENDAR}?collection=*")]}],
    });
    h.host.store.set_policy(&calendar, &policy).unwrap();
    let role = |permissions: &[String]| {
        json!({
            "$type": format!("{NS}.role"),
            "displayName": "Publisher",
            "permissions": permissions,
        })
    };
    let collection = format!("{NS}.role");
    let rkey = "publisher".to_string();
    let members = members_space(&did);
    let make = Write::Create {
        collection: collection.clone(),
        rkey: rkey.clone(),
        value: role(&[format!("repo:{EVENT}?action=create")]),
    };
    h.host.space_write(&did, &members, &[make]).await.unwrap();
    membership(&h, &did, &bob.did, &["member", "publisher"]).await;

    let app = App::new("console");
    let given = group_auth(&h, &app, &bob, &json!({"group": did, "space": calendar})).await;
    assert_eq!(given.status, 200, "{}", given.body);
    assert_eq!(
        given.body["repoCollections"],
        json!([{"collection": EVENT}])
    );
    let token = given.body["accessJwt"].as_str().unwrap();
    let put =
        |key: &str| json!({"repo": did, "collection": EVENT, "rkey": key, "record": record(EVENT)});
    let wrote = app
        .call(
            &h,
            "com.atproto.repo.createRecord",
            token,
            Some(&put("first")),
        )
        .await;
    assert_eq!(wrote.status, 200, "{}", wrote.body);

    let changed = Write::Update {
        collection,
        rkey,
        value: role(&[format!("repo:{EVENT}?action=update")]),
    };
    h.host
        .space_write(&did, &members, &[changed])
        .await
        .unwrap();
    let refused = app
        .call(
            &h,
            "com.atproto.repo.createRecord",
            token,
            Some(&put("second")),
        )
        .await;
    assert_eq!(refused.error(), (403, "Forbidden"));

    let body =
        json!({"repo": did, "space": calendar, "collection": EVENT, "record": record(EVENT)});
    let in_space = app
        .call(&h, "com.atproto.space.createRecord", token, Some(&body))
        .await;
    assert_eq!(in_space.status, 200, "{}", in_space.body);
}

#[tokio::test]
async fn gives_a_token_to_change_a_space_to_one_its_policy_lets() {
    let h = start(&[], false).await;
    let (did, calendar, [_, bob, _]) = group(&h).await;
    // Bob, a member, writes events, and so has a token, but no say over
    // the space itself until its policy gives him one.
    let app = App::new("console");
    let body = json!({"group": did, "space": calendar});
    let said = group_auth(&h, &app, &bob, &body).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert!(!said.body["scope"].as_str().unwrap().contains("manage="));
    let policy = json!({"$type": format!("{NS}.policy"), "grants": [
        {"role": "member", "read": true, "permissions": [format!("space:{CALENDAR}?collection={EVENT}&manage=update")]},
    ]});
    h.host.store.set_policy(&calendar, &policy).unwrap();
    let said = group_auth(&h, &app, &bob, &body).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let scope = said.body["scope"].as_str().unwrap();
    assert!(scope.contains("manage=update"));
    assert!(!scope.contains("repo:"));
    assert!(!scope.contains("blob:"));
    assert_eq!(said.body["repoCollections"], json!([]));
    // A space not made yet: a token only for one who may make it.
    let later = json!({"group": did, "space": format!("at:space/{did}/{CALENDAR}/later")});
    let said = group_auth(&h, &app, &bob, &later).await;
    assert_eq!(said.error(), (403, "Forbidden"), "{}", said.body);
}
