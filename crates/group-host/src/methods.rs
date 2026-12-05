//! What XRPC asks of a call to any method the host holds the lexicon of
//! ([`crate::lexicons`]), whoever answers it, as `@atproto/xrpc-server`
//! has it: the call made with the HTTP method the lexicon's type takes,
//! with a body of an encoding the method takes, else refused as
//! `InvalidRequest` before its handler runs; and a procedure whose
//! lexicon names no output answering nothing, with no body at all.

use crate::lexicons::lexicons;
use atproto_server::Error;
use axum::body::{Body, HttpBody};
use axum::extract::Request;
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE, TRANSFER_ENCODING};
use axum::http::{HeaderMap, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::Value;

/// Checks the call `request` makes to a method the host has the lexicon
/// of, then answers it as that lexicon says ([`answered`]). Any other
/// request passes as it came.
pub async fn shape(request: Request, next: Next) -> Response {
    let nsid = atproto_server::method(request.uri().path()).unwrap_or_default();
    let def = lexicons()
        .def(nsid)
        .filter(|d| matches!(d["type"].as_str(), Some("query" | "procedure")));
    let Some(def) = def else {
        return next.run(request).await;
    };
    if let Err(refused) = asked(def, &request) {
        return refused.into_response();
    }
    answered(def, next.run(request).await)
}

/// Refuses a call to the method `def` describes made the wrong way, as
/// the reference says it: by an HTTP method other than its type's (a
/// query's GET, or HEAD; a procedure's POST); or, to a method that takes
/// input, with no body, no `Content-Type`, or one it does not take.
fn asked(def: &Value, request: &Request) -> Result<(), Error> {
    let (expected, also) = match def["type"].as_str() {
        Some("query") => (Method::GET, Method::HEAD),
        _ => (Method::POST, Method::POST),
    };
    let method = request.method();
    if method != expected && method != also {
        let said = format!("Incorrect HTTP method ({method}) expected {expected}");
        return Err(Error::invalid_request(said));
    }
    let Some(takes) = def["input"]["encoding"].as_str() else {
        return Ok(());
    };
    if missing(request.headers(), request.body()) {
        let said = "A request body is expected but none was provided";
        return Err(Error::invalid_request(said));
    }
    let Some(encoding) = encoding(request.headers()) else {
        let said = "Request encoding (Content-Type) required but not provided";
        return Err(Error::invalid_request(said));
    };
    let mut takes = takes.split(',').map(str::trim);
    match takes.any(|t| t == "*/*" || t == encoding) {
        true => Ok(()),
        false => Err(Error::invalid_request(format!(
            "Wrong request encoding (Content-Type): {encoding}"
        ))),
    }
}

/// Whether a request has no body: its headers name none, and none
/// arrives, as an HTTP/2 request that sends one may name no length.
fn missing(headers: &HeaderMap, body: &Body) -> bool {
    let named = headers.contains_key(TRANSFER_ENCODING) || headers.contains_key(CONTENT_LENGTH);
    !named && body.is_end_stream()
}

/// The type of a request's `Content-Type`, lower case and without its
/// parameters.
fn encoding(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(CONTENT_TYPE)?.to_str().ok()?;
    let kind = value.split(';').next().unwrap_or_default().trim();
    kind.contains('/').then(|| kind.to_ascii_lowercase())
}

/// `res`, the answer to the method `def` describes, with no body if the
/// method is a procedure that has no output and it succeeded: what its
/// handler said is dropped, its headers but the body's kept.
fn answered(def: &Value, res: Response) -> Response {
    let nothing = def["type"] == "procedure" && def.get("output").is_none();
    if !nothing || !res.status().is_success() {
        return res;
    }
    let (mut parts, _) = res.into_parts();
    parts.headers.remove(CONTENT_TYPE);
    parts.headers.remove(CONTENT_LENGTH);
    Response::from_parts(parts, Body::empty())
}
