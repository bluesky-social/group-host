//! The group's writes to its repo in a space, through atproto's space
//! methods, answered as atproto's PDS answers an account's: bodies and
//! records held to their sizes, a record's `$type` and numbers as the data
//! model has them, `validate` as asked, and each refusal by its name.

mod common;

use atproto::{Value, drisl};
use common::groups::*;
use common::oauth::*;
use common::spaces::*;
use common::{Running, start};
use serde_json::{Value as Json, json};

const FORUM: &str = "com.example.forum";
const NOTE: &str = "com.example.note";
const SP: &str = "com.atproto.space";

/// A group Alice started, an app she signed in to it that writes any
/// forum's records and makes and deletes forums, its token, and a forum
/// whose policy lets admins write anything there.
async fn forum(h: &Running) -> (String, App, String, String) {
    let [alice, ..] = people(h).await;
    let body = json!({"handle": RIDERS, "displayName": "Riders"});
    let did = start_group(h, &alice, body).await;
    let scope = format!(
        "atproto space:{FORUM}?collection=* space:{FORUM}?manage=create&manage=update&manage=delete"
    );
    let app = App::loopback(&scope);
    let signed = app.sign_in(h, &alice, &did).await;
    let token = signed["access_token"].as_str().unwrap().to_string();
    let policy = json!({"$type": "org.atgrp.policy", "grants": [
        {"role": "admin", "read": true, "permissions": [format!("space:{FORUM}?collection=*")]},
    ]});
    let made = json!({"spaceType": FORUM, "skey": "forum", "policy": policy});
    let said = app
        .call(h, &format!("{SP}.createSpace"), &token, Some(&made))
        .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let space = format!("at:space/{did}/{FORUM}/forum");
    (did, app, token, space)
}

/// `name`, one of the space methods, asked with `body` as it is written.
async fn raw(h: &Running, app: &App, token: &str, name: &str, body: &str) -> Said {
    let nsid = format!("{SP}.{name}");
    for _ in 0..2 {
        let req = h
            .http
            .post(format!("{}/xrpc/{nsid}", h.url))
            .header("content-type", "application/json")
            .body(body.to_string())
            .header("authorization", format!("DPoP {token}"))
            .header("dpop", app.resource_proof(h, "POST", &nsid, token));
        let said = app.said(req).await;
        let stale = said
            .headers
            .get("www-authenticate")
            .is_some_and(|v| v.to_str().unwrap().contains("use_dpop_nonce"));
        if !stale {
            return said;
        }
    }
    panic!("no nonce taken")
}

/// `name`, one of the space methods, asked with `body`.
async fn write(h: &Running, app: &App, token: &str, name: &str, body: Json) -> Said {
    app.call(h, &format!("{SP}.{name}"), token, Some(&body))
        .await
}

/// `base` as a body of exactly `n` bytes, its `pad` field long enough.
fn padded(n: usize, base: &Json, pad: &[&str]) -> String {
    let with = |s: String| {
        let mut body = base.clone();
        let mut at = &mut body;
        for key in &pad[..pad.len() - 1] {
            at = &mut at[*key];
        }
        at[pad[pad.len() - 1]] = json!(s);
        body.to_string()
    };
    let bare = with(String::new()).len();
    let body = with("x".repeat(n - bare));
    assert_eq!(body.len(), n);
    body
}

/// The CID of a record as the host keeps it.
fn cid(record: &Json) -> String {
    drisl::cid(&Value::from_json(record).unwrap()).to_string()
}

#[tokio::test]
async fn bodies_are_held_to_their_methods_limits() {
    let h = start(&[], false).await;
    let (did, app, token, space) = forum(&h).await;
    let at = json!({"space": space, "repo": did, "collection": NOTE, "rkey": "big"});

    // createRecord, putRecord and applyWrites take a million bytes.
    let mut create = at.clone();
    create["record"] = json!({"$type": NOTE});
    let said = raw(
        &h,
        &app,
        &token,
        "createRecord",
        &padded(1_000_000, &create, &["record", "s"]),
    )
    .await;
    assert_eq!(said.status, 200, "{}", said.body);
    let over = padded(1_000_001, &create, &["record", "s"]);
    for name in ["createRecord", "putRecord"] {
        let said = raw(&h, &app, &token, name, &over).await;
        assert_eq!(said.error(), (413, "PayloadTooLargeError"), "{name}");
    }
    let apply = json!({"space": space, "repo": did, "writes": [
        {"$type": format!("{SP}.applyWrites#create"), "collection": NOTE, "value": {"$type": NOTE}},
    ]});
    let over = padded(1_000_001, &apply, &["pad"]);
    let said = raw(&h, &app, &token, "applyWrites", &over).await;
    assert_eq!(said.error(), (413, "PayloadTooLargeError"));

    // deleteRecord and clearRecords, 150 KiB.
    let clear = json!({"space": space, "repo": did});
    for (name, base) in [("deleteRecord", &at), ("clearRecords", &clear)] {
        let said = raw(&h, &app, &token, name, &padded(153_601, base, &["pad"])).await;
        assert_eq!(said.error(), (413, "PayloadTooLargeError"), "{name}");
        let said = raw(&h, &app, &token, name, &padded(153_600, base, &["pad"])).await;
        assert_eq!((said.status, said.body), (200, json!({})), "{name}");
    }

    // A body that is not JSON is no input.
    let said = raw(&h, &app, &token, "createRecord", "{").await;
    assert_eq!(said.error(), (400, "InvalidRequest"));
    // Who calls is checked before what they sent: that body, with a token
    // the host never gave, is refused for the token.
    let said = raw(&h, &app, "never", "createRecord", "{").await;
    assert_eq!(said.error(), (401, "invalid_token"), "{}", said.body);
}

#[tokio::test]
async fn a_record_is_at_most_a_mebibyte_of_drisl() {
    let h = start(&[], false).await;
    let (did, app, token, space) = forum(&h).await;
    // Integers written short in JSON and long in DRISL: within the body's
    // limit, over the record's.
    let numbers = vec![9_000_000_000_000_000_i64; 100_000];
    for (size, wanted) in [(1_048_576, 200), (1_048_577, 400)] {
        let mut s = 0;
        let record = loop {
            let record = json!({"$type": NOTE, "a": numbers, "s": "x".repeat(s)});
            let len = drisl::encode(&Value::from_json(&record).unwrap()).len();
            match len.cmp(&size) {
                std::cmp::Ordering::Equal => break record,
                std::cmp::Ordering::Less => s += size - len,
                std::cmp::Ordering::Greater => s -= 1,
            }
        };
        let text = record.to_string().replace("9000000000000000", "9e15");
        let body = format!(
            r#"{{"space":"{space}","repo":"{did}","collection":"{NOTE}","rkey":"r{size}","record":{text}}}"#
        );
        assert!(body.len() < 1_000_000);
        let said = raw(&h, &app, &token, "createRecord", &body).await;
        assert_eq!(said.status, wanted, "{size}: {}", said.body);
        if wanted == 200 {
            assert_eq!(said.body["cid"], cid(&record));
        } else {
            assert_eq!(said.error(), (400, "InvalidRequest"));
        }
    }
}

#[tokio::test]
async fn a_record_takes_its_collections_type_and_whole_numbers() {
    let h = start(&[], false).await;
    let (did, app, token, space) = forum(&h).await;
    // Whole numbers however written, and no $type: the record of its
    // collection, its integers.
    let body = format!(
        r#"{{"space":"{space}","repo":"{did}","collection":"{NOTE}","rkey":"n","record":{{"n":1e3,"m":1000.0,"e":2E2,"z":-0}}}}"#
    );
    let said = raw(&h, &app, &token, "createRecord", &body).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let kept = json!({"$type": NOTE, "n": 1000, "m": 1000, "e": 200, "z": 0});
    assert_eq!(said.body["cid"], cid(&kept));
    let stored = h.host.group_record(&did, &space, NOTE, "n").unwrap();
    assert_eq!(stored, Some(kept));
    // Each write of applyWrites likewise.
    let apply = json!({"space": space, "repo": did, "writes": [
        {"$type": format!("{SP}.applyWrites#create"), "collection": NOTE, "rkey": "t", "value": {"text": "hi"}},
    ]});
    let said = write(&h, &app, &token, "applyWrites", apply).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let typed = json!({"$type": NOTE, "text": "hi"});
    assert_eq!(said.body["results"][0]["cid"], cid(&typed));

    // A $type of another collection, a float, a record that is not an
    // object, a collection or key out of syntax, a repo that is no DID:
    // none is input.
    let at = json!({"space": space, "repo": did, "collection": NOTE, "rkey": "x"});
    let with = |key: &str, value: Json| {
        let mut body = at.clone();
        body[key] = value;
        body
    };
    let other = with("record", json!({"$type": "com.example.other"}));
    let float = with("record", json!({"$type": NOTE, "ratio": 1.5}));
    let text = with("record", json!("hello"));
    let missing = at.clone();
    let mut collection = with("record", json!({}));
    collection["collection"] = json!("not a collection");
    let mut rkey = with("record", json!({}));
    rkey["rkey"] = json!("no/key");
    let mut handle = with("record", json!({}));
    handle["repo"] = json!(RIDERS);
    for (n, body) in [other, float, text, missing, collection, rkey, handle]
        .into_iter()
        .enumerate()
    {
        for name in ["createRecord", "putRecord"] {
            let said = write(&h, &app, &token, name, body.clone()).await;
            assert_eq!(said.error(), (400, "InvalidRequest"), "{n} {name}");
        }
    }
    let delete = with("rkey", json!("no/key"));
    let said = write(&h, &app, &token, "deleteRecord", delete).await;
    assert_eq!(said.error(), (400, "InvalidRequest"));
    // A space with a fragment, which the lexicon's format takes and no
    // space is.
    let mut fragment = with("rkey", json!("k"));
    fragment["space"] = json!(format!("{space}#/x"));
    let said = write(&h, &app, &token, "deleteRecord", fragment).await;
    assert_eq!(said.error(), (400, "InvalidRequest"));
    let apply = json!({"space": space, "repo": did, "writes": [
        {"$type": format!("{SP}.applyWrites#create"), "collection": NOTE, "value": {"$type": "com.example.other"}},
    ]});
    let said = write(&h, &app, &token, "applyWrites", apply).await;
    assert_eq!(said.error(), (400, "InvalidRequest"));
    // A repo that is another's, as its DID: not the group's to write.
    let mut theirs = with("record", json!({}));
    theirs["repo"] = json!("did:plc:someoneelse");
    let said = write(&h, &app, &token, "createRecord", theirs).await;
    assert_eq!(said.error(), (403, "Forbidden"));
}

#[tokio::test]
async fn validate_is_as_asked() {
    let h = start(&[], false).await;
    let (did, app, token, space) = forum(&h).await;
    let at = |rkey: &str, collection: &str, record: Json, validate: Option<bool>| {
        let mut body = json!({"space": space, "repo": did, "collection": collection, "rkey": rkey, "record": record});
        if let Some(v) = validate {
            body["validate"] = json!(v);
        }
        body
    };
    let note = json!({"$type": NOTE, "text": "hi"});
    for name in ["createRecord", "putRecord"] {
        // Unasked, unknown; asked not to, no status.
        let said = write(
            &h,
            &app,
            &token,
            name,
            at(&format!("{name}1"), NOTE, note.clone(), None),
        )
        .await;
        assert_eq!(said.body["validationStatus"], "unknown", "{}", said.body);
        let said = write(
            &h,
            &app,
            &token,
            name,
            at(&format!("{name}2"), NOTE, note.clone(), Some(false)),
        )
        .await;
        assert_eq!(said.status, 200, "{}", said.body);
        assert!(said.body.get("validationStatus").is_none(), "{}", said.body);
        // Asked to, of a record whose lexicon the host does not know:
        // refused; of one it does, valid.
        let said = write(
            &h,
            &app,
            &token,
            name,
            at(&format!("{name}3"), NOTE, note.clone(), Some(true)),
        )
        .await;
        assert_eq!(said.error(), (400, "InvalidRequest"));
        let said = write(
            &h,
            &app,
            &token,
            name,
            at(
                &format!("{name}4"),
                RULE,
                json!({"$type": RULE, "title": "Be kind", "text": "Be kind."}),
                Some(true),
            ),
        )
        .await;
        assert_eq!(said.body["validationStatus"], "valid", "{}", said.body);
    }
    // validate is a boolean.
    let said = write(&h, &app, &token, "createRecord", {
        let mut body = at("v", NOTE, note.clone(), None);
        body["validate"] = json!("yes");
        body
    })
    .await;
    assert_eq!(said.error(), (400, "InvalidRequest"));

    let batch = |validate: Option<bool>| {
        let mut body = json!({"space": space, "repo": did, "writes": [
            {"$type": format!("{SP}.applyWrites#create"), "collection": NOTE, "value": note},
        ]});
        if let Some(v) = validate {
            body["validate"] = json!(v);
        }
        body
    };
    let said = write(&h, &app, &token, "applyWrites", batch(None)).await;
    assert_eq!(said.body["results"][0]["validationStatus"], "unknown");
    let said = write(&h, &app, &token, "applyWrites", batch(Some(false))).await;
    assert_eq!(said.status, 200, "{}", said.body);
    assert!(said.body["results"][0].get("validationStatus").is_none());
    let said = write(&h, &app, &token, "applyWrites", batch(Some(true))).await;
    assert_eq!(said.error(), (400, "InvalidRequest"));
}

#[tokio::test]
async fn a_record_there_or_not_is_named() {
    let h = start(&[], false).await;
    let (did, app, token, space) = forum(&h).await;
    let body = json!({"space": space, "repo": did, "collection": NOTE, "rkey": "one", "record": {"$type": NOTE}});
    let said = write(&h, &app, &token, "createRecord", body.clone()).await;
    assert_eq!(said.status, 200, "{}", said.body);
    let said = write(&h, &app, &token, "createRecord", body).await;
    assert_eq!(said.error(), (400, "RecordAlreadyExists"));
    let apply = |kind: &str, rkey: &str| {
        let mut w =
            json!({"$type": format!("{SP}.applyWrites#{kind}"), "collection": NOTE, "rkey": rkey});
        if kind != "delete" {
            w["value"] = json!({"$type": NOTE});
        }
        json!({"space": space, "repo": did, "writes": [w]})
    };
    let said = write(&h, &app, &token, "applyWrites", apply("create", "one")).await;
    assert_eq!(said.error(), (400, "RecordAlreadyExists"));
    for kind in ["update", "delete"] {
        let said = write(&h, &app, &token, "applyWrites", apply(kind, "none")).await;
        assert_eq!(said.error(), (400, "RecordNotFound"), "{kind}");
    }
}

#[tokio::test]
async fn a_space_of_the_groups_own_must_be_there() {
    let h = start(&[], false).await;
    let (did, app, token, space) = forum(&h).await;
    let record = json!({"$type": NOTE});
    let nowhere = format!("at:space/{did}/{FORUM}/nowhere");
    // Deleted, or never made: a write that would make a commit finds no
    // space, and one that would not is answered as if it were there.
    let gone = json!({"space": space});
    let said = write(&h, &app, &token, "deleteSpace", gone).await;
    assert_eq!(said.status, 200, "{}", said.body);
    for at in [&space, &nowhere] {
        let one =
            json!({"space": at, "repo": did, "collection": NOTE, "rkey": "a", "record": record});
        for name in ["createRecord", "putRecord"] {
            let said = write(&h, &app, &token, name, one.clone()).await;
            assert_eq!(said.error(), (400, "SpaceNotFound"), "{name} {at}");
        }
        let apply = json!({"space": at, "repo": did, "writes": [
            {"$type": format!("{SP}.applyWrites#delete"), "collection": NOTE, "rkey": "a"},
        ]});
        let said = write(&h, &app, &token, "applyWrites", apply).await;
        assert_eq!(said.error(), (400, "SpaceNotFound"), "{at}");
        let said = write(&h, &app, &token, "deleteRecord", one.clone()).await;
        assert_eq!((said.status, said.body), (200, json!({})), "{at}");
        let none = json!({"space": at, "repo": did, "writes": []});
        let said = write(&h, &app, &token, "applyWrites", none).await;
        assert_eq!(
            (said.status, said.body),
            (200, json!({"results": []})),
            "{at}"
        );
        assert_eq!(h.host.store.space_head(&did, at).unwrap(), None);
    }
}

#[tokio::test]
async fn the_published_collections_are_not_written_as_records() {
    let h = start(&[], false).await;
    let (did, app, token, space) = forum(&h).await;
    for collection in ["com.atproto.space.policy", "com.atproto.memberspace.member"] {
        let one = json!({"space": space, "repo": did, "collection": collection, "rkey": "self", "record": {"$type": collection}});
        for name in ["createRecord", "putRecord", "deleteRecord"] {
            let said = write(&h, &app, &token, name, one.clone()).await;
            assert_eq!(said.error(), (400, "InvalidRequest"), "{name} {collection}");
        }
        let apply = json!({"space": space, "repo": did, "writes": [
            {"$type": format!("{SP}.applyWrites#delete"), "collection": collection, "rkey": "self"},
        ]});
        let said = write(&h, &app, &token, "applyWrites", apply).await;
        assert_eq!(said.error(), (400, "InvalidRequest"), "{collection}");
    }
    // Nor is the group's index of its spaces, which only the host keeps,
    // in any space.
    let index = format!("{NS}.space");
    let one = json!({"space": space, "repo": did, "collection": index, "rkey": "x", "record": {"$type": index}});
    let said = write(&h, &app, &token, "createRecord", one).await;
    assert_eq!(said.error(), (403, "Forbidden"));
}
