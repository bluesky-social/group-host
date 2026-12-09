//! The resource server's half of OAuth: a request to one of the group's
//! PDS methods made with a token this host issued, checked. The token is
//! sent as `Authorization: DPoP <token>`, with a proof of the request that
//! hashes it, signed by the key the token is bound to. A refusal is 401
//! with a `WWW-Authenticate` challenge and the nonce for the next proof,
//! as RFC 9449 has a resource server answer.

use crate::Host;
use crate::oauth::OAuthError;
use crate::oauth_store::Grant;
use crate::scopes::Permissions;
use crate::time::now_millis;
use crate::xrpc::internal;
use atproto::jose;
use atproto_server::Error;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use std::sync::Arc;

/// A request made with a token: the grant it is of, and what it may do.
#[derive(Clone)]
pub struct Acting {
    pub grant: Grant,
    pub permissions: Permissions,
}

impl Host {
    /// Keeps word in `group`'s log of what was done as it.
    pub fn record(
        &self,
        group: &str,
        member: &str,
        client: Option<&str>,
        action: &str,
    ) -> anyhow::Result<()> {
        let activity = crate::oauth_store::Activity {
            member: member.into(),
            client_id: client.map(String::from),
            action: action.into(),
            at: now_millis(),
        };
        self.store.record_activity(group, &activity)
    }

    /// A refused token as XRPC's error: a 401 with its DPoP challenge and
    /// the nonce for the next proof, as headers a page on another origin
    /// may read.
    pub(crate) fn refuse(&self, error: &'static str, description: impl Into<String>) -> Error {
        let description = description.into();
        let challenge = format!(
            r#"DPoP error="{error}", error_description="{}""#,
            description.replace('"', "'")
        );
        // Header text by its making: printable, the description's quotes
        // swapped out, and the nonce base64url.
        let challenge =
            HeaderValue::from_str(&challenge).unwrap_or(HeaderValue::from_static("DPoP"));
        let nonce = self.dpop_nonce(now_millis());
        let nonce = HeaderValue::from_str(&nonce).unwrap_or(HeaderValue::from_static(""));
        Error::new(StatusCode::UNAUTHORIZED, error, description)
            .header(header::WWW_AUTHENTICATE, challenge)
            .header(HeaderName::from_static("dpop-nonce"), nonce)
    }

    /// The grant the token on a request of `method` to `path` is of, once
    /// the token is current and the request proved by its key.
    pub fn acting(&self, headers: &HeaderMap, method: &str, path: &str) -> Result<Acting, Error> {
        let authorization = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        let Some((scheme, token)) = authorization.and_then(|a| a.split_once(' ')) else {
            return Err(Error::new(
                StatusCode::UNAUTHORIZED,
                "AuthMissing",
                "a token is required",
            ));
        };
        let now = now_millis();
        if scheme.eq_ignore_ascii_case("Bearer") {
            return self.session(token, now);
        }
        if !scheme.eq_ignore_ascii_case("DPoP") {
            return Err(self.refuse("invalid_token", "a token is DPoP or Bearer"));
        }
        let found = self.store.grant_by_access(&jose::sha256(token), now);
        let grant = found.map_err(internal)?;
        let grant =
            grant.ok_or_else(|| self.refuse("invalid_token", "an unknown or lapsed token"))?;
        let proof = self.dpop_proof(headers, method, path, Some(token), now);
        let proof = proof.map_err(|e: OAuthError| self.refuse(e.error, e.description))?;
        let proof =
            proof.ok_or_else(|| self.refuse("invalid_dpop_proof", "DPoP proof required"))?;
        // A session from an app password has no key, and is no DPoP token.
        if proof.jkt != grant.dpop_jkt {
            return Err(self.refuse("invalid_token", "the DPoP key is not the token's"));
        }
        self.store.touch(&grant.id, now).map_err(internal)?;
        let permissions = Permissions::new(&grant.scope, &grant.group);
        Ok(Acting { grant, permissions })
    }
}

/// A group session's call, found before the call's lexicon check
/// (`Methods::auth_first_for`), as the reference checks who calls before
/// what they sent, then taken by the handler as `Extension<Acting>`.
impl FromRequestParts<Arc<Host>> for Acting {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, host: &Arc<Host>) -> Result<Acting, Error> {
        host.acting(&parts.headers, parts.method.as_str(), parts.uri.path())
    }
}
