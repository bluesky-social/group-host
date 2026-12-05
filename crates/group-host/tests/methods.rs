//! A call to any method the host has the lexicon of, made the wrong way,
//! refused as the reference refuses it, before its handler runs; and a
//! procedure with no output answering nothing.

mod common;

use common::start;
use serde_json::Value as Json;

/// What the host answers `method` to `nsid`, with `content_type` and
/// `body` if given: its status, its JSON or null, and its type.
async fn ask(
    h: &common::Running,
    method: reqwest::Method,
    nsid: &str,
    content_type: Option<&str>,
    body: Option<&str>,
) -> (u16, Json, Option<String>) {
    let mut req = h.http.request(method, format!("{}/xrpc/{nsid}", h.url));
    if let Some(kind) = content_type {
        req = req.header("content-type", kind);
    }
    if let Some(body) = body {
        // Its length named, an empty one among them, as a browser names it.
        req = req.header("content-length", body.len());
        req = req.body(body.to_string());
    }
    let res = req.send().await.unwrap();
    let status = res.status().as_u16();
    let kind = res.headers().get("content-type");
    let kind = kind.map(|k| k.to_str().unwrap().to_string());
    (status, res.json().await.unwrap_or(Json::Null), kind)
}

/// That `said` is a refusal as `InvalidRequest`, saying `message`.
#[track_caller]
fn invalid(said: (u16, Json, Option<String>), message: &str) {
    assert_eq!(
        (said.0, said.1["error"].as_str(), said.1["message"].as_str()),
        (400, Some("InvalidRequest"), Some(message)),
        "{}",
        said.1
    );
}

#[tokio::test]
async fn refuses_a_method_asked_the_wrong_way_as_invalid_request() {
    let h = start(&[], false).await;
    let sync = "com.atproto.space.authorizeSpaceSync";
    let json = Some("application/json");
    use reqwest::Method;
    // A procedure by GET, a query by POST, and either by another method.
    let said = ask(&h, Method::GET, sync, None, None).await;
    invalid(said, "Incorrect HTTP method (GET) expected POST");
    let said = ask(
        &h,
        Method::HEAD,
        "com.atproto.space.deleteSpace",
        None,
        None,
    )
    .await;
    assert_eq!(said.0, 400);
    let said = ask(
        &h,
        Method::POST,
        "com.atproto.space.getSpace",
        json,
        Some("{}"),
    )
    .await;
    invalid(said, "Incorrect HTTP method (POST) expected GET");
    let said = ask(&h, Method::PUT, "com.atproto.space.getSpace", None, None).await;
    invalid(said, "Incorrect HTTP method (PUT) expected GET");
    let said = ask(&h, Method::POST, "org.atgrp.internal.getGroup", None, None).await;
    invalid(said, "Incorrect HTTP method (POST) expected GET");
    // A query by HEAD reaches its handler, as by GET.
    let said = ask(
        &h,
        Method::HEAD,
        "com.atproto.server.describeServer",
        None,
        None,
    )
    .await;
    assert_eq!(said.0, 200);
    // A procedure's input of an encoding it does not take, of none, or
    // missing.
    let said = ask(&h, Method::POST, sync, Some("text/plain"), Some("{}")).await;
    invalid(said, "Wrong request encoding (Content-Type): text/plain");
    let said = ask(&h, Method::POST, sync, Some("nonsense"), Some("{}")).await;
    invalid(
        said,
        "Request encoding (Content-Type) required but not provided",
    );
    let said = ask(&h, Method::POST, sync, None, Some("{}")).await;
    invalid(
        said,
        "Request encoding (Content-Type) required but not provided",
    );
    // A body of no length is there, empty, and has no encoding.
    let said = ask(&h, Method::POST, sync, None, Some("")).await;
    invalid(
        said,
        "Request encoding (Content-Type) required but not provided",
    );
    // One its headers do not name, that never comes, is missing.
    let said = ask(&h, Method::POST, sync, None, None).await;
    invalid(said, "A request body is expected but none was provided");
    let archive = "com.atproto.space.importRepo";
    let said = ask(&h, Method::POST, archive, json, Some("{}")).await;
    invalid(
        said,
        "Wrong request encoding (Content-Type): application/json",
    );
    // One it takes, however it is written, reaches the handler.
    let kind = Some("Application/JSON; charset=utf-8");
    let said = ask(&h, Method::POST, sync, kind, Some("{}")).await;
    let message = said.1["message"].as_str().unwrap_or_default();
    assert!(!message.contains("encoding"), "{message}");
    // A method the host has no lexicon of is its handler's to answer.
    let said = ask(&h, Method::GET, "com.atproto.repo.createRecord", None, None).await;
    assert_ne!(said.0, 400);
}

#[tokio::test]
async fn a_procedure_with_no_output_refused_says_why() {
    let h = start(&[], false).await;
    let json = Some("application/json");
    let said = ask(
        &h,
        reqwest::Method::POST,
        "com.atproto.space.deleteSpace",
        json,
        Some(r#"{"space":"at:space/did:plc:nobody/com.example.group/x"}"#),
    )
    .await;
    assert_eq!(said.0, 401);
    assert_eq!(said.1["error"], "AuthMissing");
    assert_eq!(said.2.as_deref(), Some("application/json"));
}
