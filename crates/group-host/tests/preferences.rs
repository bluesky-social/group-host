//! A group's preferences in Bluesky's apps: kept here, as an account's PDS
//! keeps them, and read and replaced whole by an app signed in as the
//! group, as far as its token and its member's roles reach.

mod common;

use common::groups::*;
use common::oauth::{App, Said};
use common::spaces::*;
use common::{Running, start};
use group_host::group::members_space;
use group_host::repo::Write;
use serde_json::{Value as Json, json};

const GET: &str = "app.bsky.actor.getPreferences";
const PUT: &str = "app.bsky.actor.putPreferences";
const BSKY: &str = "did:web:api.bsky.app#bsky_appview";
const GENERIC: &str = "atproto transition:generic";

fn feeds() -> Json {
    json!({
        "$type": "app.bsky.actor.defs#savedFeedsPrefV2",
        "items": [{"id": "1", "type": "timeline", "value": "following", "pinned": true}],
    })
}

fn adult() -> Json {
    json!({"$type": "app.bsky.actor.defs#adultContentPref", "enabled": false})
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

/// Riders, Alice's; Bob a publisher, who may do anything as the group.
async fn group(h: &Running) -> (String, [Authority; 3]) {
    let [alice, bob, carol] = people(h).await;
    let did = start_group(
        h,
        &alice,
        json!({"handle": RIDERS, "displayName": "Riders"}),
    )
    .await;
    let value = json!({"$type": format!("{NS}.role"), "displayName": "Publisher", "permissions": ["repo:*"]});
    let write = Write::Create {
        collection: format!("{NS}.role"),
        rkey: "publisher".into(),
        value,
    };
    h.host
        .space_write(&did, &members_space(&did), &[write])
        .await
        .unwrap();
    put_membership(h, &did, &bob.did, &["member", "publisher"]).await;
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

/// `nsid` called with `app`'s `token` and `headers`, `body` its bytes as
/// JSON (a POST) or none (a GET), once more with the host's nonce if it
/// asks.
async fn send(
    h: &Running,
    app: &App,
    token: &str,
    nsid: &str,
    headers: &[(&str, &str)],
    body: Option<Vec<u8>>,
) -> Said {
    let mut said = None;
    for _ in 0..2 {
        let url = format!("{}/xrpc/{nsid}", h.url);
        let (method, req) = match &body {
            Some(b) => (
                "POST",
                h.http
                    .post(url)
                    .header("content-type", "application/json")
                    .body(b.clone()),
            ),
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

/// The preferences `app` reads with `token`, asked as `headers` say.
async fn read(h: &Running, app: &App, token: &str, headers: &[(&str, &str)]) -> Json {
    let said = send(h, app, token, GET, headers, None).await;
    assert_eq!(said.status, 200, "{}", said.body);
    said.body
}

/// `preferences` put with `token`: what the host answered.
async fn put(h: &Running, app: &App, token: &str, preferences: Json) -> Said {
    let body = serde_json::to_vec(&json!({"preferences": preferences})).unwrap();
    send(h, app, token, PUT, &[], Some(body)).await
}

#[tokio::test]
async fn are_kept_here_read_and_replaced_whole() {
    let h = start(&[], false).await;
    let (did, [alice, bob, _]) = group(&h).await;
    let (app, token) = signed_in(&h, &alice, &did, GENERIC).await;
    assert_eq!(
        read(&h, &app, &token, &[]).await,
        json!({"preferences": []})
    );

    let said = put(&h, &app, &token, json!([feeds(), adult()])).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(
        read(&h, &app, &token, &[]).await,
        json!({"preferences": [feeds(), adult()]})
    );
    // Put again, they are what was put, and nothing kept from before.
    let said = put(&h, &app, &token, json!([adult()])).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(
        read(&h, &app, &token, &[]).await,
        json!({"preferences": [adult()]})
    );
    // Asked of a Bluesky AppView, they are still the ones kept here.
    let bsky = [("atproto-proxy", BSKY)];
    assert_eq!(
        read(&h, &app, &token, &bsky).await,
        json!({"preferences": [adult()]})
    );
    let hosted = [("atproto-proxy", "did:web:bsky.example#bsky_appview")];
    assert_eq!(
        read(&h, &app, &token, &hosted).await,
        json!({"preferences": [adult()]})
    );

    // Another group's are its own.
    let hikers = start_group(
        &h,
        &bob,
        json!({"handle": "hikers.groups.test", "displayName": "Hikers"}),
    )
    .await;
    let (theirs, their_token) = signed_in(&h, &bob, &hikers, GENERIC).await;
    assert_eq!(
        read(&h, &theirs, &their_token, &[]).await,
        json!({"preferences": []})
    );

    // None put, none kept.
    let said = put(&h, &app, &token, json!([])).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(
        read(&h, &app, &token, &[]).await,
        json!({"preferences": []})
    );

    // A group deleted takes its preferences with it.
    let said = put(&h, &theirs, &their_token, json!([feeds()])).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let lxm = format!("{INTERNAL}.deleteGroup");
    let body = json!({"group": hikers});
    let (status, said) = post(&h, &lxm, &body, &[auth(&h, &bob, &lxm)]).await;
    assert_eq!(status, 200, "{said}");
    let conn = rusqlite::Connection::open(h.data.path().join("host.sqlite")).unwrap();
    let left: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM preference WHERE did = ?1",
            [&hikers],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn takes_only_bluesky_preferences_an_app_may_set() {
    let h = start(&[], false).await;
    let (did, [alice, ..]) = group(&h).await;
    let (app, token) = signed_in(&h, &alice, &did, GENERIC).await;
    let said = put(&h, &app, &token, json!([feeds()])).await;
    assert_eq!(said.status, 200, "{}", said.body);

    let details = "app.bsky.actor.defs#personalDetailsPref";
    // A preference with no `$type` is refused by the lexicon's check, as
    // the reference PDS refuses it; the rest by the host, as the
    // reference's own handler refuses them.
    let untyped = |i: usize| {
        format!("Input/preferences/{i} must be an object which includes the \"$type\" property")
    };
    for (preferences, message) in [
        (json!([feeds(), {"enabled": true}]), untyped(1)),
        (json!(["feeds"]), untyped(0)),
        (json!([{"$type": 7}]), untyped(0)),
        (
            json!([{"$type": "com.example.pref"}]),
            "Some preferences are not in the app.bsky namespace".into(),
        ),
        (
            json!([{"$type": "app.bskyish.pref"}]),
            "Some preferences are not in the app.bsky namespace".into(),
        ),
        // A birth date is a datetime, or none, by the lexicon's check.
        (
            json!([{"$type": details, "birthDate": "2000-01-01"}]),
            "Input/preferences/0/birthDate must be a valid datetime".into(),
        ),
        (
            json!([{"$type": details, "birthDate": 2000}]),
            "Input/preferences/0/birthDate must be a string".into(),
        ),
    ] {
        let said = put(&h, &app, &token, preferences.clone()).await;
        assert_eq!(said.error(), (400, "InvalidRequest"), "{preferences}");
        assert_eq!(said.body["message"], message, "{preferences}");
    }
    for (body, message) in [
        (json!({}), "Input must have the property \"preferences\""),
        (
            json!({"preferences": {"a": 1}}),
            "Input/preferences must be an array",
        ),
    ] {
        let bytes = serde_json::to_vec(&body).unwrap();
        let said = send(&h, &app, &token, PUT, &[], Some(bytes)).await;
        assert_eq!(said.error(), (400, "InvalidRequest"), "{body}");
        assert_eq!(said.body["message"], message);
    }
    let said = send(&h, &app, &token, PUT, &[], Some(b"{nope".to_vec())).await;
    assert_eq!(said.error(), (400, "InvalidRequest"), "{}", said.body);
    // As much as the reference PDS takes, and no more: refused as its
    // body-parser refuses a JSON body past its limit.
    let long = json!({"$type": "app.bsky.actor.defs#mutedWordsPref", "items": [{"value": "x".repeat(150 * 1024)}]});
    let said = put(&h, &app, &token, json!([long])).await;
    assert_eq!(said.error(), (413, "PayloadTooLargeError"), "{}", said.body);
    // None of those changed what was kept.
    assert_eq!(
        read(&h, &app, &token, &[]).await,
        json!({"preferences": [feeds()]})
    );

    // An age the PDS would work out from a birth date is never kept.
    let age = json!({"$type": "app.bsky.actor.defs#declaredAgePref", "isOverAge18": true});
    let said = put(&h, &app, &token, json!([age, adult()])).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(
        read(&h, &app, &token, &[]).await,
        json!({"preferences": [adult()]})
    );
}

#[tokio::test]
async fn keep_a_birth_date_and_read_the_age_it_makes() {
    let h = start(&[], false).await;
    let (did, [alice, ..]) = group(&h).await;
    let (app, token) = signed_in(&h, &alice, &did, GENERIC).await;
    let details = "app.bsky.actor.defs#personalDetailsPref";
    let declared = "app.bsky.actor.defs#declaredAgePref";

    // As Bluesky's app sets one: every preference read, the birth date
    // among them, put back whole.
    let born = json!({"$type": details, "birthDate": "2000-01-01T00:00:00.000Z"});
    let said = put(&h, &app, &token, json!([feeds(), born])).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let adult_age =
        json!({"$type": declared, "isOverAge13": true, "isOverAge16": true, "isOverAge18": true});
    let read_back = read(&h, &app, &token, &[]).await;
    assert_eq!(
        read_back,
        json!({"preferences": [feeds(), born, adult_age]})
    );
    let said = put(&h, &app, &token, read_back["preferences"].clone()).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(read(&h, &app, &token, &[]).await, read_back);

    // A birth date a year ago makes an age under every line.
    let year_ago = group_host::time::iso(group_host::time::now_millis() - 366 * 86_400_000);
    let young = json!({"$type": details, "birthDate": year_ago});
    let said = put(&h, &app, &token, json!([young])).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let child_age = json!({"$type": declared, "isOverAge13": false, "isOverAge16": false, "isOverAge18": false});
    assert_eq!(
        read(&h, &app, &token, &[]).await,
        json!({"preferences": [young, child_age]})
    );

    // Personal details without a birth date make no age.
    let none = json!({"$type": details});
    let said = put(&h, &app, &token, json!([none])).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert_eq!(
        read(&h, &app, &token, &[]).await,
        json!({"preferences": [none]})
    );
}

#[tokio::test]
async fn need_a_token_that_may_call_them_from_a_member_who_still_may() {
    let h = start(&[], false).await;
    let (did, [alice, bob, _]) = group(&h).await;
    let (status, said) = get(&h, GET, "", &[]).await;
    assert_eq!((status, said["error"].as_str()), (401, Some("AuthMissing")));

    // A token for the group's own records calls no AppView's methods.
    let (app, token) = signed_in(&h, &alice, &did, "atproto repo:app.bsky.feed.post").await;
    // Who calls is checked before what they sent: a body without the
    // preferences its lexicon requires, with a token the host never gave,
    // is refused for the token.
    let said = send(&h, &app, "never", PUT, &[], Some(b"{}".to_vec())).await;
    assert_eq!(said.error(), (401, "invalid_token"), "{}", said.body);
    let body = serde_json::to_vec(&json!({"preferences": []})).unwrap();
    for (nsid, body) in [(GET, None), (PUT, Some(body.clone()))] {
        let said = send(&h, &app, &token, nsid, &[], body).await;
        assert_eq!(said.error(), (403, "ScopeMissingError"), "{}", said.body);
        let needed = format!("rpc:{nsid}?aud=did:web:api.bsky.app%23bsky_appview");
        assert_eq!(
            said.body["message"],
            format!("Missing required scope \"{needed}\"")
        );
    }
    // One that may read them may not change them.
    let scope = format!("atproto rpc:{GET}?aud=did:web:api.bsky.app%23bsky_appview");
    let (app, token) = signed_in(&h, &alice, &did, &scope).await;
    assert_eq!(
        read(&h, &app, &token, &[]).await,
        json!({"preferences": []})
    );
    let said = put(&h, &app, &token, json!([feeds()])).await;
    assert_eq!(said.error(), (403, "ScopeMissingError"), "{}", said.body);

    // A publisher's app, until Bob is one no longer.
    let (app, token) = signed_in(&h, &bob, &did, GENERIC).await;
    let said = put(&h, &app, &token, json!([feeds()])).await;
    assert_eq!(said.status, 200, "{}", said.body);
    put_membership(&h, &did, &bob.did, &["member"]).await;
    let said = send(&h, &app, &token, GET, &[], None).await;
    assert_eq!(said.error(), (403, "Forbidden"), "{}", said.body);

    // An app password's session, as any app that signs in with one.
    let lxm = format!("{INTERNAL}.createAppPassword");
    let body = json!({"group": did, "name": "Phone"});
    let (status, made) = post(&h, &lxm, &body, &[auth(&h, &alice, &lxm)]).await;
    assert_eq!(status, 200, "{made}");
    let signed = json!({"identifier": RIDERS, "password": made["password"]});
    let (status, session) = post(&h, "com.atproto.server.createSession", &signed, &[]).await;
    assert_eq!(status, 200, "{session}");
    let bearer = format!("Bearer {}", session["accessJwt"].as_str().unwrap());
    let body = json!({"preferences": [adult()]});
    let (status, said) = post(&h, PUT, &body, &[("authorization", bearer.clone())]).await;
    assert_eq!(status, 200, "{said}");
    let (status, said) = get(&h, GET, "", &[("authorization", bearer)]).await;
    assert_eq!((status, said), (200, json!({"preferences": [adult()]})));
}
