//! XRPC's failures, as atproto's servers answer them: atproto-server's
//! [`Error`], an HTTP status and `{error, message}`, and the host's ways
//! of making one; and bodies read up to a limit.

use crate::limits::Spent;
use atproto_server::{Error, RateLimit};
use axum::body::{Body, Bytes};
use axum::http::StatusCode;
use axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN;
use axum::response::Response;
use std::fmt::Display;

/// What went wrong inside the host: the database, or a server it asked.
/// The caller is told only that something did; the log, which reads the
/// [`Error`] the answer keeps, says what.
pub fn internal(err: impl Display) -> Error {
    Error::internal(err.to_string())
}

/// A refusal past a limit, until its window ends.
impl From<Spent> for Error {
    fn from(spent: Spent) -> Error {
        let limit = RateLimit {
            limit: spent.limit.into(),
            remaining: 0,
            reset: spent.resets.unsigned_abs(),
            window: spent.window.unsigned_abs(),
        };
        Error::rate_limited(limit, spent.retry_after.unsigned_abs())
    }
}

/// A refusal past a limit, readable by a browser app on any origin, which
/// is to wait as its headers say.
pub async fn open_when_limited(mut res: Response) -> Response {
    let limited = res.extensions().get::<Error>();
    if limited.is_some_and(|e| e.rate_limit.is_some()) {
        let any = axum::http::HeaderValue::from_static("*");
        res.headers_mut().insert(ACCESS_CONTROL_ALLOW_ORIGIN, any);
    }
    res
}

/// A request's body, at most `limit` bytes, read once its caller is known
/// to be let send one: a longer body, or one cut off, is refused as
/// `too_large`, as the method's lexicon names it.
pub async fn read_body(body: Body, limit: u64, too_large: &'static str) -> Result<Bytes, Error> {
    let most = usize::try_from(limit).unwrap_or(usize::MAX);
    axum::body::to_bytes(body, most).await.map_err(|e| {
        let said = format!("a body of {limit} bytes at most, read whole: {e}");
        Error::new(StatusCode::PAYLOAD_TOO_LARGE, too_large, said)
    })
}

/// A response's bytes, if they are no more than `max`: a document or a
/// picture fetched over plain HTTP, where an XRPC call's answer is
/// capped by `Xrpc::at_most`.
pub(crate) async fn capped(mut res: reqwest::Response, max: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = res.chunk().await.ok()? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > max {
            return None;
        }
    }
    Some(bytes)
}
