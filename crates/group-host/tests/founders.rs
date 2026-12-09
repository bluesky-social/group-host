//! Who a host starts groups for: its founders, admitted by an invite code,
//! an operator or an app the host trusts, and its operators, always; or
//! anyone, with invites off.

mod common;

use atproto::{Curve, Keypair};
use common::groups::*;
use common::spaces::{Authority, now};
use common::{Running, start};
use group_host::limits;
use serde_json::{Value as Json, json};

const REDEEM: &str = "org.atgrp.internal.redeemInviteCode";
const CREATE_CODE: &str = "org.atgrp.internal.createInviteCode";
const DISABLE_CODE: &str = "org.atgrp.internal.disableInviteCode";
const LIST_CODES: &str = "org.atgrp.internal.listInviteCodes";
const ADD: &str = "org.atgrp.internal.addFounder";
const REMOVE: &str = "org.atgrp.internal.removeFounder";
const LIST_FOUNDERS: &str = "org.atgrp.internal.listFounders";
const CREATE_GROUP: &str = "org.atgrp.internal.createGroup";

/// A host starting groups by invite, run by the first of three people
/// who sign in at a directory it reads: the people, and the host.
async fn by_invite(vars: &[(&str, &str)]) -> ([Authority; 3], Running) {
    let directory = start(&[], false).await;
    let people = people(&directory).await;
    let plc = directory.host.config.plc_url.clone();
    let op = people[0].did.clone();
    let mut all = vec![
        ("PLC_URL", plc.as_str()),
        ("HOST_ADMINS", op.as_str()),
        ("INVITE_REQUIRED", "true"),
    ];
    all.extend_from_slice(vars);
    let h = start(&all, false).await;
    (people, h)
}

async fn call(h: &Running, who: &Authority, lxm: &str, body: Json) -> (u16, Json) {
    post(h, lxm, &body, &[auth(h, who, lxm)]).await
}

async fn ask(h: &Running, who: &Authority, lxm: &str, query: &str) -> (u16, Json) {
    get(h, lxm, query, &[auth(h, who, lxm)]).await
}

fn error(said: &(u16, Json)) -> (u16, &str) {
    (said.0, said.1["error"].as_str().unwrap_or_default())
}

/// A new code from the operator `op`, for `uses` people.
async fn code(h: &Running, op: &Authority, uses: u32) -> String {
    let said = call(h, op, CREATE_CODE, json!({ "useCount": uses })).await;
    assert_eq!(said.0, 200, "{}", said.1);
    said.1["code"].as_str().unwrap().to_string()
}

async fn redeem(h: &Running, who: &Authority, code: &str) -> (u16, Json) {
    call(h, who, REDEEM, json!({ "code": code })).await
}

/// Whether `who` may start a group here, as getViewer says.
async fn may_start(h: &Running, who: &Authority) -> bool {
    let lxm = format!("{INTERNAL}.getViewer");
    let (status, said) = ask(h, who, &lxm, "").await;
    assert_eq!(status, 200, "{said}");
    said["actor"]["canCreateGroup"].as_bool().unwrap()
}

async fn found(h: &Running, who: &Authority, label: &str) -> (u16, Json) {
    let handle = format!("{label}.groups.test");
    let body = json!({ "handle": handle, "displayName": label });
    call(h, who, CREATE_GROUP, body).await
}

#[tokio::test]
async fn starts_groups_only_for_founders_and_its_operators() {
    let ([op, bob, _], h) = by_invite(&[]).await;
    let (status, described) = h.get("com.atproto.server.describeServer", "").await;
    assert_eq!(status, 200);
    assert_eq!(described["inviteCodeRequired"], true);
    // Bob is no founder: refused, and told why.
    assert!(!may_start(&h, &bob).await);
    let said = found(&h, &bob, "riders").await;
    assert_eq!(error(&said), (403, "NotAllowed"));
    assert!(said.1["message"].as_str().unwrap().contains("by invite"));
    // Its operator is one, admitted by no one.
    assert!(may_start(&h, &op).await);
    assert_eq!(found(&h, &op, "hikers").await.0, 200);
    // An operator redeeming spends nothing.
    let one = code(&h, &op, 1).await;
    assert_eq!(redeem(&h, &op, &one).await.0, 200);
    assert_eq!(redeem(&h, &bob, &one).await.0, 200);
}

#[tokio::test]
async fn with_invites_off_starts_groups_for_anyone() {
    let ([op, bob, carol], h) = by_invite(&[("INVITE_REQUIRED", "false")]).await;
    let (_, described) = h.get("com.atproto.server.describeServer", "").await;
    assert_eq!(described["inviteCodeRequired"], false);
    assert!(may_start(&h, &bob).await);
    assert_eq!(found(&h, &bob, "riders").await.0, 200);
    // Redeeming spends nothing: the code still admits one.
    let one = code(&h, &op, 1).await;
    assert_eq!(redeem(&h, &bob, &one).await.0, 200);
    let (_, listed) = ask(&h, &op, LIST_CODES, "").await;
    assert_eq!(listed["codes"][0]["uses"], json!([]));
    assert_eq!(redeem(&h, &carol, "nothing-like-it").await.0, 200);
}

#[tokio::test]
async fn a_code_admits_as_many_as_its_uses_each_once() {
    let ([op, bob, carol], h) = by_invite(&[]).await;
    let directory_people = people(&h).await;
    let dana = &directory_people[0];
    let two = code(&h, &op, 2).await;
    // Made as the host's domain, then two runs of five.
    let runs: Vec<&str> = two.strip_prefix("host-test-").unwrap().split('-').collect();
    assert_eq!(runs.len(), 2, "{two}");
    for run in runs {
        assert_eq!(run.len(), 5, "{two}");
        let base32 = |c: char| c.is_ascii_lowercase() || ('2'..='7').contains(&c);
        assert!(run.chars().all(base32), "{two}");
    }
    // Typed with spaces round it and in capitals, it is the same code.
    let typed = format!("  {}  ", two.to_uppercase());
    assert_eq!(redeem(&h, &bob, &typed).await, (200, json!({})));
    assert!(may_start(&h, &bob).await);
    assert_eq!(found(&h, &bob, "riders").await.0, 200);
    // Bob, a founder already, spends nothing, by it or by any.
    assert_eq!(redeem(&h, &bob, &two).await.0, 200);
    assert_eq!(redeem(&h, &bob, "no-such-code").await.0, 200);
    assert_eq!(redeem(&h, &carol, &two).await.0, 200);
    assert!(may_start(&h, &carol).await);
    // Two used it: it admits no one more.
    let said = redeem(&h, dana, &two).await;
    assert_eq!(error(&said), (400, "InvalidInviteCode"));
    assert!(!may_start(&h, dana).await);
    let said = redeem(&h, dana, "host-test-aaaaa-aaaaa").await;
    assert_eq!(error(&said), (400, "InvalidInviteCode"));
    // Nor does a disabled one.
    let other = code(&h, &op, 5).await;
    let said = call(
        &h,
        &op,
        DISABLE_CODE,
        json!({ "code": other.to_uppercase() }),
    )
    .await;
    assert_eq!(said, (200, json!({})));
    let said = redeem(&h, dana, &other).await;
    assert_eq!(error(&said), (400, "InvalidInviteCode"));
    let said = call(&h, &op, DISABLE_CODE, json!({ "code": "no-such-code" })).await;
    assert_eq!(error(&said), (400, "InvalidInviteCode"));

    let (status, listed) = ask(&h, &op, LIST_CODES, "").await;
    assert_eq!(status, 200, "{listed}");
    let codes = listed["codes"].as_array().unwrap();
    assert_eq!(codes.len(), 2);
    assert_eq!(listed.get("cursor"), None);
    // Newest first.
    assert_eq!(codes[0]["code"], other.as_str());
    assert_eq!(codes[0]["disabled"], true);
    assert_eq!(codes[0]["useCount"], 5);
    assert_eq!(codes[0]["uses"], json!([]));
    assert_eq!(codes[1]["code"], two.as_str());
    assert_eq!(codes[1]["disabled"], false);
    assert_eq!(codes[1]["createdBy"], op.did.as_str());
    assert!(codes[1]["createdAt"].is_string());
    let used_by: Vec<&Json> = codes[1]["uses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| &u["usedBy"])
        .collect();
    assert_eq!(used_by, [&json!(bob.did), &json!(carol.did)]);
    assert!(codes[1]["uses"][0]["usedAt"].is_string());
    // A page at a time.
    let (_, first) = ask(&h, &op, LIST_CODES, "limit=1").await;
    assert_eq!(first["codes"][0]["code"], other.as_str());
    let cursor = first["cursor"].as_str().unwrap();
    let (_, next) = ask(&h, &op, LIST_CODES, &format!("limit=1&cursor={cursor}")).await;
    assert_eq!(next["codes"][0]["code"], two.as_str());
    assert_eq!(next.get("cursor"), None);
    let said = ask(&h, &op, LIST_CODES, "cursor=nonsense").await;
    assert_eq!(error(&said), (400, "InvalidRequest"));
}

#[tokio::test]
async fn a_removed_founder_keeps_their_groups_and_starts_no_more() {
    let ([op, bob, carol], h) = by_invite(&[]).await;
    let three = code(&h, &op, 3).await;
    assert_eq!(redeem(&h, &bob, &three).await.0, 200);
    let riders = found(&h, &bob, "riders").await;
    let riders = riders.1["did"].as_str().unwrap().to_string();
    let said = call(&h, &op, REMOVE, json!({ "did": bob.did })).await;
    assert_eq!(said, (200, json!({})));
    assert!(!may_start(&h, &bob).await);
    assert_eq!(error(&found(&h, &bob, "hikers").await), (403, "NotAllowed"));
    // Their group is as it was.
    let group = view(&h, &riders, Some(&bob)).await;
    assert_eq!(group["group"]["handle"], "riders.groups.test");
    // The code they used, with uses left, admits them no more.
    let said = redeem(&h, &bob, &three).await;
    assert_eq!(error(&said), (400, "InvalidInviteCode"));
    // An operator adds them back, with no code; adding again changes
    // nothing.
    for _ in 0..2 {
        let said = call(&h, &op, ADD, json!({ "did": bob.did })).await;
        assert_eq!(said, (200, json!({})));
    }
    assert!(may_start(&h, &bob).await);
    assert_eq!(redeem(&h, &carol, &three).await.0, 200);

    // Newest first, and how each was admitted.
    let (status, listed) = ask(&h, &op, LIST_FOUNDERS, "").await;
    assert_eq!(status, 200, "{listed}");
    let founders = listed["founders"].as_array().unwrap();
    assert_eq!(founders.len(), 2, "{listed}");
    assert_eq!(founders[0]["did"], carol.did.as_str());
    assert_eq!(founders[0]["inviteCode"], three.as_str());
    assert_eq!(founders[0].get("admittedBy"), None);
    assert_eq!(founders[0]["handle"], "authority.test");
    assert_eq!(founders[1]["did"], bob.did.as_str());
    assert_eq!(founders[1]["admittedBy"], op.did.as_str());
    assert_eq!(founders[1].get("inviteCode"), None);
    assert!(founders[1]["admittedAt"].is_string());
    // A page at a time.
    let (_, first) = ask(&h, &op, LIST_FOUNDERS, "limit=1").await;
    assert_eq!(first["founders"][0]["did"], carol.did.as_str());
    let cursor = first["cursor"].as_str().unwrap();
    let query = format!("limit=1&cursor={cursor}");
    let (_, next) = ask(&h, &op, LIST_FOUNDERS, &query).await;
    assert_eq!(next["founders"][0]["did"], bob.did.as_str());
    assert_eq!(next.get("cursor"), None);
    let said = ask(&h, &op, LIST_FOUNDERS, "cursor=nonsense").await;
    assert_eq!(error(&said), (400, "InvalidRequest"));
}

#[tokio::test]
async fn only_its_operators_admit_founders_and_make_codes() {
    let ([_, bob, _], h) = by_invite(&[]).await;
    let forbidden = |said: (u16, Json)| assert_eq!(error(&said), (403, "Forbidden"));
    forbidden(call(&h, &bob, CREATE_CODE, json!({ "useCount": 1 })).await);
    forbidden(call(&h, &bob, DISABLE_CODE, json!({ "code": "x" })).await);
    forbidden(call(&h, &bob, ADD, json!({ "did": bob.did })).await);
    forbidden(call(&h, &bob, REMOVE, json!({ "did": bob.did })).await);
    forbidden(ask(&h, &bob, LIST_CODES, "").await);
    forbidden(ask(&h, &bob, LIST_FOUNDERS, "").await);
    // Redeeming needs someone signed in.
    let said = post(&h, REDEEM, &json!({ "code": "x" }), &[]).await;
    assert_eq!(error(&said), (401, "AuthMissing"));
    // Who calls is checked before what they sent, as the reference
    // checks: input the lexicon refuses, from no one, from someone with a
    // token for another service, or from someone who is no operator, is
    // refused for who sent it.
    let elsewhere = |lxm| vec![auth_for(&bob, "did:web:elsewhere", lxm)];
    for (lxm, bad) in [
        (CREATE_CODE, json!({ "useCount": 0 })),
        (REDEEM, json!({ "code": 7 })),
    ] {
        let said = post(&h, lxm, &bad, &[]).await;
        assert_eq!(error(&said), (401, "AuthMissing"), "{lxm}");
        let said = post(&h, lxm, &bad, &elsewhere(lxm)).await;
        assert_eq!(error(&said), (401, "BadJwtAudience"), "{lxm}");
    }
    forbidden(call(&h, &bob, CREATE_CODE, json!({ "useCount": 0 })).await);
    let said = get(&h, LIST_FOUNDERS, "limit=0", &[]).await;
    assert_eq!(error(&said), (401, "AuthMissing"));
}

#[tokio::test]
async fn codes_tried_from_one_address_are_limited() {
    let ([_, bob, _], h) = by_invite(&[]).await;
    let now = group_host::time::now_millis();
    let all = limits::REDEEM.points;
    h.host
        .limits
        .spend(&limits::REDEEM, "127.0.0.1", all, now)
        .unwrap();
    let said = redeem(&h, &bob, "host-test-aaaaa-aaaaa").await;
    assert_eq!(error(&said), (429, "RateLimitExceeded"));
}

/// A host taking admissions from [`GRAIN`]: the app's key, the people,
/// and the host, run by the first of them.
async fn admitting() -> (Keypair, [Authority; 3], Running) {
    let grain = Issuer::serve().await;
    let (people, h) = by_invite(&grain.vars()).await;
    (grain.key, people, h)
}

async fn admit(h: &Running, who: &Authority, token: &str) -> (u16, Json) {
    call(h, who, ADMIT, json!({ "token": token })).await
}

#[tokio::test]
async fn an_app_it_trusts_admits_whom_it_vouches_for() {
    let (grain, [op, bob, carol], h) = admitting().await;
    assert!(!may_start(&h, &bob).await);
    let token = sign_jwt(&grain, &admission(&h, GRAIN, &bob.did));
    assert_eq!(
        admit(&h, &bob, &token).await,
        (200, json!({ "issuer": GRAIN }))
    );
    assert!(may_start(&h, &bob).await);
    assert_eq!(found(&h, &bob, "riders").await.0, 200);
    // Again, it changes nothing.
    assert_eq!(admit(&h, &bob, &token).await.0, 200);
    // A founder by a code, or an operator, is told who vouched, and
    // stays as they were.
    let one = code(&h, &op, 1).await;
    assert_eq!(redeem(&h, &carol, &one).await.0, 200);
    let token = sign_jwt(&grain, &admission(&h, GRAIN, &carol.did));
    assert_eq!(
        admit(&h, &carol, &token).await,
        (200, json!({ "issuer": GRAIN }))
    );
    let token = sign_jwt(&grain, &admission(&h, GRAIN, &op.did));
    assert_eq!(
        admit(&h, &op, &token).await,
        (200, json!({ "issuer": GRAIN }))
    );

    let (status, listed) = ask(&h, &op, LIST_FOUNDERS, "").await;
    assert_eq!(status, 200, "{listed}");
    let founders = listed["founders"].as_array().unwrap();
    assert_eq!(founders.len(), 2, "{listed}");
    assert_eq!(founders[0]["did"], carol.did.as_str());
    assert_eq!(founders[0]["inviteCode"], one.as_str());
    assert_eq!(founders[0].get("admittedBy"), None);
    assert_eq!(founders[1]["did"], bob.did.as_str());
    assert_eq!(founders[1]["admittedBy"], GRAIN);
    assert_eq!(founders[1].get("inviteCode"), None);
}

#[tokio::test]
async fn admissions_it_cannot_take_admit_no_one() {
    let (grain, [_, bob, carol], h) = admitting().await;
    let refused = async |token: &str| {
        let said = admit(&h, &bob, token).await;
        assert_eq!(error(&said), (400, "InvalidAdmission"), "{}", said.1);
        said.1["message"].as_str().unwrap().to_string()
    };
    // Not a token at all.
    refused("not a token").await;
    // From an app the host doesn't take admissions from.
    let said = refused(&sign_jwt(&carol.key, &admission(&h, &carol.did, &bob.did))).await;
    assert!(said.contains(&carol.did), "{said}");
    // Not signed with the app's key.
    let other = Keypair::generate(Curve::K256);
    refused(&sign_jwt(&other, &admission(&h, GRAIN, &bob.did))).await;
    // For another host, or another method.
    let mut claims = admission(&h, GRAIN, &bob.did);
    claims["aud"] = json!("did:web:elsewhere.test");
    refused(&sign_jwt(&grain, &claims)).await;
    let mut claims = admission(&h, GRAIN, &bob.did);
    claims["lxm"] = json!(REDEEM);
    refused(&sign_jwt(&grain, &claims)).await;
    // Lapsed.
    let mut claims = admission(&h, GRAIN, &bob.did);
    claims["iat"] = json!(now() - 700);
    claims["exp"] = json!(now() - 100);
    let said = refused(&sign_jwt(&grain, &claims)).await;
    assert!(said.contains("expired"), "{said}");
    // Naming no one.
    let mut claims = admission(&h, GRAIN, &bob.did);
    claims.as_object_mut().unwrap().remove("sub");
    refused(&sign_jwt(&grain, &claims)).await;
    // For someone else: refused, and told so.
    let token = sign_jwt(&grain, &admission(&h, GRAIN, &carol.did));
    let said = admit(&h, &bob, &token).await;
    assert_eq!(error(&said), (400, "AdmissionForAnother"), "{}", said.1);
    assert!(!may_start(&h, &bob).await);
    assert!(!may_start(&h, &carol).await);
    // Redeeming needs someone signed in.
    let said = post(&h, ADMIT, &json!({ "token": token }), &[]).await;
    assert_eq!(error(&said), (401, "AuthMissing"));
}

#[tokio::test]
async fn admissions_tried_from_one_address_are_limited() {
    let (grain, [_, bob, _], h) = admitting().await;
    let now = group_host::time::now_millis();
    let all = limits::REDEEM.points;
    h.host
        .limits
        .spend(&limits::REDEEM, "127.0.0.1", all, now)
        .unwrap();
    let token = sign_jwt(&grain, &admission(&h, GRAIN, &bob.did));
    let said = admit(&h, &bob, &token).await;
    assert_eq!(error(&said), (429, "RateLimitExceeded"));
}
