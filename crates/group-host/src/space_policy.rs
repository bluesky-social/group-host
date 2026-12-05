//! The policies of atproto's space alpha, beside this host's own
//! (`org.atgrp.policy`), so that a group keeps a space as any account on
//! a PDS would: `com.atproto.personalspace.policy`, which lets in the
//! authority alone; `com.atproto.memberspace.policy`, which lets in a
//! list of members, each reading, writing or both, and anyone reading or
//! writing if it says so; and `com.atproto.managedspace.policy`, which
//! asks an app (`com.atproto.managedspace.checkAccess`) each time.
//!
//! Each is kept as given, its defaults filled in and every field its
//! lexicon does not define dropped. None grants a group's roles anything
//! of its own: there, each role holds what its group-wide space
//! permissions reach (`Host::policy_view`). A memberspace's members are
//! kept beside it, as an account's grant in the space (`space_grant`).

use crate::Host;
use crate::api::invalid;
use crate::authority::Access;
use crate::rbac::POLICY;
use crate::xrpc::internal;
use atproto::did;
use atproto::service_auth::{self, Claims};
use atproto_client::xrpc::{Auth, Reply, Xrpc};
use atproto_server::Error;
use axum::http::{HeaderValue, StatusCode, header::CONTENT_TYPE};
use reqwest::Url;
use serde_json::{Value, json};

pub const PERSONAL: &str = "com.atproto.personalspace.policy";
pub const MEMBER: &str = "com.atproto.memberspace.policy";
pub const MANAGED: &str = "com.atproto.managedspace.policy";
/// A memberspace's member, as published in the authority's repo there.
pub const MEMBER_RECORD: &str = "com.atproto.memberspace.member";
/// What a space's authority asks its managing app.
pub const CHECK_ACCESS: &str = "com.atproto.managedspace.checkAccess";
/// The most a managing app's answer may be, in bytes.
const ANSWER_AT_MOST: usize = 512 * 1024;

/// Who a space's policy lets in.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    /// This host's own: the group's roles, as its grants say.
    Group,
    /// The authority alone.
    Personal,
    /// Its members, and anyone as it says.
    Member {
        public_read: bool,
        public_write: bool,
        /// The apps alone that may read it, by client ID, if it names any.
        allowed_apps: Option<Vec<String>>,
    },
    /// As its managing app, `did#service`, answers.
    Managed(String),
}

impl Rule {
    /// The rule of `policy`, a policy as kept.
    pub fn of(policy: &Value) -> Rule {
        let flag = |name: &str| policy[name] == true;
        match policy["$type"].as_str() {
            Some(PERSONAL) => Rule::Personal,
            Some(MEMBER) => Rule::Member {
                public_read: flag("publicRead"),
                public_write: flag("publicWrite"),
                allowed_apps: policy["allowedApps"].as_array().map(|apps| {
                    let apps = apps.iter().filter_map(Value::as_str);
                    apps.map(String::from).collect()
                }),
            },
            Some(MANAGED) => {
                Rule::Managed(policy["managingApp"].as_str().unwrap_or_default().into())
            }
            _ => Rule::Group,
        }
    }
}

/// Whether `policy` is published in its space, as the authority's
/// `com.atproto.space.policy/self`: this host's own always, atproto's when
/// it says `publishPolicy`.
pub fn publishes_policy(policy: &Value) -> bool {
    policy["$type"] == POLICY || policy["publishPolicy"] == true
}

/// Whether a memberspace's members are published in it, each as the
/// authority's `com.atproto.memberspace.member`.
pub fn publishes_members(policy: &Value) -> bool {
    policy["$type"] == MEMBER && policy["publishMembers"] == true
}

/// `policy`, one of atproto's, as kept: its defaults filled in, and what
/// its lexicon does not define dropped, once its lexicon has checked it,
/// as a method's input or an archive's reading does. Any other policy is
/// `UnsupportedPolicy`; a memberspace's managing app that is no
/// `did#service`, `InvalidRequest`.
pub fn normalized(policy: &Value) -> Result<Value, Error> {
    let kind = policy["$type"].as_str().unwrap_or_default();
    if ![PERSONAL, MEMBER, MANAGED].contains(&kind) {
        return Err(Error::new(
            StatusCode::BAD_REQUEST,
            "UnsupportedPolicy",
            format!("a space is kept under {POLICY}, {PERSONAL}, {MEMBER} or {MANAGED}"),
        ));
    }
    let flag = |name: &str| json!(policy[name] == true);
    Ok(match kind {
        PERSONAL => json!({ "$type": kind }),
        MEMBER => {
            let mut kept = json!({
                "$type": kind,
                "publicRead": flag("publicRead"),
                "publicWrite": flag("publicWrite"),
                "publishPolicy": flag("publishPolicy"),
                "publishMembers": flag("publishMembers"),
            });
            if let Some(apps) = policy.get("allowedApps") {
                kept["allowedApps"] = apps.clone();
            }
            kept
        }
        _ => {
            let app = policy["managingApp"]
                .as_str()
                .expect("its lexicon requires it");
            if !service_ref(app) {
                return Err(invalid("managingApp is a did#service"));
            }
            json!({"$type": kind, "managingApp": app, "publishPolicy": flag("publishPolicy")})
        }
    })
}

/// Whether `app` is `<did>#<fragment>`: a did:plc, or a did:web with no
/// path and a port only on localhost; and a fragment of what RFC 3986
/// lets one hold.
fn service_ref(app: &str) -> bool {
    let Some((did, fragment)) = app.split_once('#') else {
        return false;
    };
    let plc = did.strip_prefix("did:plc:").is_some_and(|id| {
        id.len() == 24
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    });
    let web = did
        .strip_prefix("did:web:")
        .is_some_and(|host| match host.split_once("%3A") {
            Some((name, port)) => {
                name == "localhost" && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
            }
            None => !host.is_empty() && !host.contains([':', '%']),
        });
    let allowed = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/?".contains(&b))
    };
    let mut escapes = fragment.split('%');
    let first = escapes.next().unwrap_or_default();
    let escaped = |e: &str| {
        e.len() >= 2 && e.as_bytes()[..2].iter().all(u8::is_ascii_hexdigit) && allowed(&e[2..])
    };
    (plc || web) && !fragment.is_empty() && allowed(first) && escapes.all(escaped)
}

/// Whether `reply` says, by its `Content-Type`, that its body is JSON.
fn is_json(reply: &Reply) -> bool {
    let kind = reply.headers.get(CONTENT_TYPE).map(HeaderValue::to_str);
    let kind = kind.and_then(Result::ok).unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    kind.eq_ignore_ascii_case("application/json")
}

fn undecided(why: impl std::fmt::Display) -> Error {
    Error::new(
        StatusCode::BAD_GATEWAY,
        "UpstreamFailure",
        format!("the space's managing app did not decide: {why}"),
    )
}

impl Host {
    /// Whether the managing app `app` of `authority`'s space at `uri` lets
    /// `repo` (none: anyone) do `access` there, `client` the app the
    /// reader proved it is, if it did. Asked afresh, as the authority, and
    /// at its endpoint's origin; anything but its answer, JSON as
    /// `application/json` says, is `UpstreamFailure`.
    pub(crate) async fn check_access(
        &self,
        (uri, authority, app): (&str, &str, &str),
        repo: Option<&str>,
        client: Option<&str>,
        access: Access,
    ) -> Result<bool, Error> {
        let (app_did, service) = app.split_once('#').expect("a managing app as kept");
        let doc = self.identity.document_now(app_did).await;
        let doc = doc.map_err(undecided)?;
        let endpoint = did::service(&doc, &format!("#{service}"));
        let endpoint = endpoint.and_then(|e| Url::parse(&e).ok()).filter(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.username().is_empty()
                && u.password().is_none()
        });
        let endpoint = endpoint.ok_or_else(|| undecided(format!("{app} names no endpoint")))?;
        let account = self.store.account(authority).map_err(internal)?;
        let signing = account.expect("the authority of a space here").signing;
        let now = crate::time::now_millis() as u64 / 1000;
        let claims = Claims::new(authority, app, Some(CHECK_ACCESS), now, 60);
        let auth = Auth::bearer(service_auth::sign(&signing, &claims));
        let mut params = vec![("space", uri)];
        params.extend(repo.map(|r| ("repo", r)));
        params.extend(client.map(|c| ("clientId", c)));
        let origin = endpoint.origin().ascii_serialization();
        let at = Xrpc::new(self.guarded.clone(), &origin).at_most(ANSWER_AT_MOST);
        let said = at.query_raw(CHECK_ACCESS, &params, Some(&auth)).await;
        let said = said.map_err(undecided)?;
        let json = is_json(&said);
        let said: Value = serde_json::from_slice(&said.body).unwrap_or_default();
        let (true, Some(read), Some(write)) =
            (json, said["read"].as_bool(), said["write"].as_bool())
        else {
            return Err(undecided("its answer has no read and write, as JSON"));
        };
        Ok(match access {
            Access::Read => read,
            Access::Write => write,
        })
    }
}
