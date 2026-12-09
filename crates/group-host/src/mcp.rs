//! The MCP server: an MCP client, as an AI app is, acting as a member in
//! one of their groups, with what the member's roles there allow and
//! nothing more. Its tools are `group_host_mcp`'s, each carried out here
//! as the member, listed and called through atproto-server's MCP tools
//! ([`Tools`]).
//!
//! The host is the client's MCP server, at `/mcp`, and the OAuth server
//! it signs in at, as MCP's authorization spec has it: atproto-server's
//! MCP issuer ([`Issuer`]), its connections, spent DPoP proofs and the
//! requests waiting on the console in atproto-sqlite's stores, beside the
//! host's own tables. Its issuer is `<PUBLIC_URL>/mcp`, its metadata at
//! `/.well-known/oauth-authorization-server/mcp`, since the host's origin
//! is the issuer of its atproto OAuth server, where apps sign in *as* a
//! group; their tokens are not each other's. An MCP client names itself
//! by a client ID metadata document, or registers itself (RFC 7591), kept
//! in the host's table of them ([`McpClients`]).
//!
//! Where the member says yes is the console's approval page, signed in as
//! themselves: the MCP client's request is parked, one more the page
//! reads with `getAuthorization`, and the member picks the group, which
//! the connection keeps (`Connection::app`). A connection keeps no session
//! at the member's PDS: each tool call is the member's own, in that
//! group, as the console's are, the host asking itself as them. Put out
//! of the group, they and their MCP clients can do nothing there, and its
//! connections end.

use crate::Host;
use crate::api::invalid;
use crate::config::Config;
use crate::group::space_uri;
use crate::group_api::{Member, group_of};
use crate::oauth_resource::Acting;
use crate::oauth_store::Grant;
use crate::rbac::NS;
use crate::repo::{Write, record_cid};
use crate::schema::org::atgrp::internal::{list_connected_apps, revoke_connected_app};
use crate::scopes::Permissions;
use crate::store::Store;
use crate::time::{iso, now_millis};
use crate::xrpc::internal;
use anyhow::Result;
use atproto::format::Datetime;
use atproto::jose;
use atproto::space::SpaceRef;
use atproto_client::oauth::StoreError;
use atproto_server::Error;
use atproto_server::lexicon::Params;
use atproto_server::mcp_auth::{
    self, Client, Connected, Connection, Issuer, NotAuthorized, Paths, Registrations,
};
use atproto_server::mcp_tools::{Policy, ToolError, Tools};
use atproto_server::methods::Sent;
use atproto_server::sign_in::{Keep, SignIn, Site};
use axum::body::{Body, Bytes};
use axum::extract::{RawQuery, State};
use axum::http::request::Parts;
use axum::http::{Request, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use group_host_mcp::{Message, Plan, Tool};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

/// What a request an MCP client made is named by, on the approval page.
pub const PREFIX: &str = "urn:group-host:mcp:";
/// How long an MCP client's request waits to be approved, and its code to
/// be exchanged.
const REQUEST_FOR: Duration = Duration::from_secs(10 * 60);
/// How long its access token lasts, and a connection from its last
/// refresh.
const ACCESS_FOR: Duration = Duration::from_secs(60 * 60);
const REFRESH_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a registered client that never connected is kept.
const UNUSED_FOR: i64 = 24 * 60 * 60_000;
/// What a client that registered with no name is called.
const UNNAMED: &str = "An AI app";

/// Who an MCP client acts as: the member, in the group they connected it
/// to, and when.
#[derive(Debug, Clone, PartialEq)]
pub struct McpGrant {
    pub id: String,
    pub group: String,
    pub member: String,
    pub client_id: String,
    pub client_name: String,
    pub created_at: i64,
    pub used_at: i64,
}

impl McpGrant {
    /// Who `c` acts as.
    fn of(c: &Connection) -> McpGrant {
        McpGrant {
            id: c.id.clone(),
            group: c.app["group"].as_str().unwrap_or_default().to_string(),
            member: c.did.clone(),
            client_id: c.client_id.clone(),
            client_name: c.client_name.clone().unwrap_or(c.client_id.clone()),
            created_at: c.created_at,
            used_at: c.used_at,
        }
    }
}

impl Store {
    /// Keeps a client that registered itself: its name, and where it
    /// may be sent back to.
    pub fn register_mcp_client(
        &self,
        id: &str,
        name: &str,
        redirects: &[String],
        now: i64,
    ) -> Result<()> {
        // Registering is anyone's: one never connected goes after a day.
        // One a member connected stays, to connect again.
        let stale = "DELETE FROM mcp_client WHERE created_at < ?1 AND connected = 0";
        self.conn().execute(stale, [now - UNUSED_FOR])?;
        let sql =
            "INSERT INTO mcp_client (id, name, redirect_uris, created_at) VALUES (?1, ?2, ?3, ?4)";
        let redirects = serde_json::to_string(redirects)?;
        self.conn()
            .execute(sql, params![id, name, redirects, now])?;
        Ok(())
    }

    /// A registered client's name and redirect URIs.
    pub fn registered_mcp_client(&self, id: &str) -> Result<Option<(String, Vec<String>)>> {
        let sql = "SELECT name, redirect_uris FROM mcp_client WHERE id = ?1";
        let found = self.conn().query_row(sql, [id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        });
        let found = found.optional()?;
        Ok(found.map(|(name, uris)| (name, serde_json::from_str(&uris).unwrap_or_default())))
    }

    /// Marks a registered client as one a member connected: kept, to
    /// connect again.
    fn connected_mcp_client(&self, id: &str) -> Result<()> {
        let sql = "UPDATE mcp_client SET connected = 1 WHERE id = ?1";
        self.conn().execute(sql, [id])?;
        Ok(())
    }
}

/// The clients registered here, in the host's table of them: each given
/// refresh tokens.
struct McpClients(Store);

impl Registrations for McpClients {
    fn register(&self, client: &Client) -> Result<String, StoreError> {
        let id = jose::random(16);
        let name = client.name.as_deref().unwrap_or(UNNAMED);
        let kept = self
            .0
            .register_mcp_client(&id, name, &client.redirect_uris, now_millis());
        kept.map_err(StoreError::failed)?;
        Ok(id)
    }

    fn get(&self, id: &str) -> Result<Option<Client>, StoreError> {
        let found = self.0.registered_mcp_client(id);
        let found = found.map_err(StoreError::failed)?;
        Ok(found.map(|(name, redirect_uris)| Client {
            id: id.to_string(),
            name: Some(name),
            redirect_uris,
            refresh: true,
            registered: true,
        }))
    }
}

/// The MCP server's OAuth server, for `/mcp` on `PUBLIC_URL`, over the
/// console's OAuth client, signing nobody in at their PDS: each
/// connection is approved on the console, and keeps no session there.
/// As the host's own server was: its issuer `<PUBLIC_URL>/mcp`, every
/// client given refresh tokens, a request and its code waiting
/// [`REQUEST_FOR`], an access token lasting [`ACCESS_FOR`], a connection
/// [`REFRESH_FOR`] from its last refresh, and no limit on requests.
/// Fails for a `PUBLIC_URL` that is no site's.
pub(crate) fn issuer(config: &Config, console: &SignIn, store: &Store) -> Result<Issuer> {
    let site = Site::new(&config.public_url)?;
    let sign_in = SignIn::new(site, console.oauth().clone()).keep(Keep::Nothing);
    let paths = Paths {
        issuer: "/mcp".into(),
        ..Paths::default()
    };
    let stores = store.stores();
    let issuer = Issuer::new(sign_in, "/mcp")?
        .paths(paths)?
        .named("Your groups")
        .registrations(Arc::new(McpClients(store.clone())))
        .connections(stores.connections())
        .proofs(stores.proofs())
        .requests(stores.requests())
        .parking_prefix(PREFIX)
        .parked_for(REQUEST_FOR)
        .code_for(REQUEST_FOR)
        .access_for(ACCESS_FOR)
        .lasting(REFRESH_FOR)
        .always_refresh(true)
        .per_minute(None);
    Ok(issuer)
}

/// The MCP server's routes: its metadata, and its OAuth server's (the
/// issuer's, but for the approval page, which is the console's). The
/// console's methods for a member's MCP clients are routed with the
/// host's other methods ([`crate::methods`]).
pub(crate) fn routes(issuer: &Issuer) -> Router<Arc<Host>> {
    let served: Router = issuer.routes_without_page().with_state(issuer.clone());
    let paths = Paths::default();
    let mut router = Router::new()
        .route("/mcp", post(mcp))
        .route(&paths.authorize, get(authorize));
    for path in [
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-authorization-server/mcp",
        paths.token.as_str(),
        paths.register.as_str(),
        paths.revoke.as_str(),
    ] {
        router = router.route_service(path, served.clone());
    }
    router
}

impl Host {
    /// The MCP clients `member` connected to `group`, the most lately used
    /// first.
    fn mcp_clients_of(&self, group: &str, member: &str) -> Result<Vec<McpGrant>, Error> {
        let kept = self.mcp.connections_of(member)?;
        let of_group = kept.iter().filter(|c| c.app["group"] == group);
        let mut out: Vec<McpGrant> = of_group.map(McpGrant::of).collect();
        out.sort_by(|a, b| b.used_at.cmp(&a.used_at).then(a.id.cmp(&b.id)));
        Ok(out)
    }

    /// `member`'s connections of `client` in `group`, ended.
    async fn disconnect_mcp_client(
        &self,
        group: &str,
        member: &str,
        client: &str,
    ) -> Result<(), Error> {
        let of = |c: &Connection| c.app["group"] == group && c.client_id == client;
        self.mcp.end_where(member, of).await.map(drop)
    }

    /// `member`'s MCP clients in `group`, disconnected: they act as them
    /// there no more.
    pub(crate) async fn end_mcp_connections(&self, group: &str, member: &str) -> Result<(), Error> {
        let of = |c: &Connection| c.app["group"] == group;
        self.mcp.end_where(member, of).await.map(drop)
    }

    /// The request `uri` names, parked as the console's approval page
    /// shows it, or taken as it is `answered`.
    fn mcp_request(&self, uri: &str, answered: bool) -> Result<mcp_auth::Request, Error> {
        let parked = match answered {
            true => self.mcp.unpark(uri)?,
            false => self.mcp.parked(uri)?,
        };
        parked.ok_or_else(expired)
    }
}

/// An MCP client's authorization request: checked, parked, and the
/// browser sent to the console to say yes to it. A client asks for no
/// scope: what it may do is what the member's roles allow.
async fn authorize(
    State(host): State<Arc<Host>>,
    RawQuery(query): RawQuery,
) -> Result<Response, Error> {
    let request = match host.mcp.request(&query.unwrap_or_default()).await {
        Ok(request) => request,
        Err(NotAuthorized::Page(refused)) => return Ok(refused.into_response()),
        Err(NotAuthorized::Redirect(back)) => return Ok(Redirect::to(&back).into_response()),
    };
    let id = host.mcp.park(&request)?;
    let console = &host.config.console_url;
    let mut approve = reqwest::Url::parse(&format!("{console}/authorize")).expect("a URL");
    approve.query_pairs_mut().append_pair("request_uri", &id);
    Ok(Redirect::to(approve.as_str()).into_response())
}

/// The pending request `uri` names, for the console: the client, and the
/// groups the member could connect it to.
pub(crate) fn mcp_view(host: &Host, uri: &str, me: &str) -> Result<Value, Error> {
    let request = host.mcp_request(uri, false)?;
    let mut groups = Vec::new();
    // It asks for no scope: it does what the member's roles allow.
    for group in host.groups_of(me)? {
        groups.push(host.offered(&group, me, &[], &Default::default())?);
    }
    let client = &request.client;
    let name = client.name.as_deref().unwrap_or(&client.id);
    Ok(json!({
        "client": {"clientId": client.id, "name": name},
        "requested": [],
        "labels": [],
        "groups": groups,
        "mcp": true,
    }))
}

fn expired() -> Error {
    Error::new(
        StatusCode::BAD_REQUEST,
        "ExpiredRequest",
        "this sign-in request has expired; go back to the app and try again",
    )
}

/// Approves an MCP client's request for `me` in `group`: where to send the
/// browser back to, with its code.
pub(crate) async fn approve(
    host: &Host,
    uri: &str,
    me: &str,
    group: &str,
) -> Result<String, Error> {
    group_of(host, group)?;
    host.active(group)?;
    let roles = host.roles(group, me).map_err(internal)?;
    if roles.is_empty() {
        let said = "you hold no role in this group";
        return Err(Error::new(StatusCode::FORBIDDEN, "Forbidden", said));
    }
    let request = host.mcp_request(uri, true)?;
    let grant = mcp_auth::Grant {
        did: me.to_string(),
        app: json!({ "group": group }),
        ..mcp_auth::Grant::default()
    };
    let back = host.mcp.approve(&request, grant).await?;
    let client = &request.client.id;
    host.store.connected_mcp_client(client).map_err(internal)?;
    tracing::info!(member = me, client, group, "an MCP client connected");
    Ok(back)
}

/// Declines an MCP client's request: where to send the browser back to.
pub(crate) fn decline(host: &Host, uri: &str) -> Result<String, Error> {
    let request = host.mcp_request(uri, true)?;
    Ok(host.mcp.decline(&request))
}

/// A tool's arguments as a query's parameters: each value as text, a
/// list's each in turn.
fn query_of(args: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (k, v) in args.as_object().into_iter().flatten() {
        let items = match v {
            Value::Array(items) => items.clone(),
            one => vec![one.clone()],
        };
        for item in items {
            let text = match item {
                Value::String(s) => s,
                other => other.to_string(),
            };
            out.push((k.clone(), text));
        }
    }
    out
}

impl Host {
    /// A session as `who`'s group for the space at `uri`, as a group token
    /// `who`'s member asked for it would be: its scope what their roles
    /// there grant now.
    fn session_for(&self, who: &McpGrant, uri: &str) -> Result<(Acting, SpaceRef), Error> {
        let group = &who.group;
        let space = SpaceRef::parse(uri).map_err(|e| invalid(e.to_string()))?;
        let (_, _, scope) = self.group_scope(group, &who.member, uri, &space)?;
        let now = now_millis();
        let grant = Grant {
            id: who.id.clone(),
            group: group.clone(),
            member: who.member.clone(),
            client_id: who.client_id.clone(),
            client_auth: json!({"method": "none"}),
            scope: scope.clone(),
            dpop_jkt: String::new(),
            access_expires: now,
            expires_at: now,
            created_at: now,
            source: "mcp".into(),
            used_at: None,
        };
        let acting = Acting {
            permissions: Permissions::new(&scope, group),
            grant,
        };
        Ok((acting, space))
    }

    /// Writes a record of `who`'s group as the group, as `Plan::Write`
    /// says: `record` at `rkey`, or at a new key, or with none deletes the
    /// one at `rkey`, in its space at `uri`. What a group session `who`'s
    /// member approved for that space would write, its scope what their
    /// roles there grant now, kept to the same rules.
    async fn record_as(
        &self,
        who: &McpGrant,
        uri: &str,
        collection: String,
        rkey: Option<String>,
        record: Option<Value>,
    ) -> Result<Value, Error> {
        let group = &who.group;
        let (acting, space) = self.session_for(who, uri)?;
        let rkey = rkey.unwrap_or_else(|| self.clock.next());
        let write = match &record {
            None => Write::Delete { collection, rkey },
            Some(value) => Write::Update {
                collection,
                rkey,
                value: value.clone(),
            },
        };
        let writes = std::slice::from_ref(&write);
        let written = self.write_as(&acting, uri, &space, writes, true, false);
        written.await?;
        let (collection, rkey) = write.path();
        let mut out = json!({"uri": format!("{uri}/{group}/{collection}/{rkey}")});
        if let Some(value) = &record {
            out["cid"] = json!(record_cid(collection, value)?.to_string());
        }
        Ok(out)
    }

    /// Labels `subject` with `val` as `who`'s group, beside it, as
    /// `Plan::Label` says; with `undo`, deletes each label of that value
    /// on it there.
    async fn label_as(
        &self,
        who: &McpGrant,
        subject: &str,
        cid: Option<&str>,
        val: &str,
        undo: bool,
    ) -> Result<Value, Error> {
        let group = &who.group;
        let space = group_host_mcp::label_space(group, subject);
        let space = space.ok_or_else(|| {
            invalid("subject is an account's DID, or a record's URI in one of the group's spaces")
        })?;
        let collection = || group_host_mcp::LABEL.to_string();
        if !undo {
            let record = group_host_mcp::label_record(subject, cid, val, &iso(now_millis()));
            return self
                .record_as(who, &space, collection(), None, Some(record))
                .await;
        }
        let kept = self.group_records(group, &space, group_host_mcp::LABEL);
        let kept = kept.map_err(internal)?;
        let mut uris = Vec::new();
        for (rkey, _) in kept
            .iter()
            .filter(|(_, r)| group_host_mcp::labels(r, subject, val))
        {
            let gone = self.record_as(who, &space, collection(), Some(rkey.clone()), None);
            uris.push(gone.await?["uri"].clone());
        }
        if uris.is_empty() {
            return Err(invalid(format!("no {val} label on {subject} to take back")));
        }
        Ok(json!({ "uris": uris }))
    }

    /// Carries out `plan` as `who`, in their group: a method asked as the
    /// console asks it, a record written as their own session for the
    /// group would.
    async fn carry_out(self: &Arc<Self>, who: &McpGrant, plan: Plan) -> Result<Value, String> {
        let said = |e: Error| format!("{}: {}", e.error, e.message);
        match plan {
            Plan::Call {
                nsid,
                procedure,
                mut input,
            } => {
                input["group"] = json!(who.group);
                self.ask_as(who, &nsid, procedure, &input).await
            }
            Plan::Write {
                space,
                collection,
                rkey,
                record,
            } => {
                let uri = space_uri(&who.group, &space, "self");
                let written = self.record_as(who, &uri, collection, rkey, record);
                written.await.map_err(said)
            }
            Plan::Label {
                subject,
                cid,
                val,
                undo,
            } => {
                let labelled = self.label_as(who, &subject, cid.as_deref(), &val, undo);
                labelled.await.map_err(said)
            }
            Plan::Invite { person, record } => {
                let written = self.invite_as(who, &person, record).await;
                written.map_err(said)
            }
            Plan::Edit {
                space,
                rkey,
                records,
            } => {
                let uri = space_uri(&who.group, &space, "self");
                let mut done = Vec::new();
                for (collection, fields) in records {
                    let kept = self.group_record(&who.group, &uri, &collection, &rkey);
                    let kept = kept.map_err(internal).map_err(said)?;
                    let kept = kept.unwrap_or_default();
                    let write = group_host_mcp::edited(
                        &kept,
                        space.clone(),
                        collection,
                        rkey.clone(),
                        fields,
                    );
                    done.push(Box::pin(self.carry_out(who, write)).await?);
                }
                Ok(json!({ "written": done }))
            }
            Plan::Grant {
                role,
                permissions,
                can_assign,
                undo,
            } => {
                let members = crate::group::members_space(&who.group);
                let collection = format!("{NS}.role");
                let kept = self.group_record(&who.group, &members, &collection, &role);
                let kept = kept.map_err(internal).map_err(said)?;
                let kept = kept.unwrap_or_default();
                let write = group_host_mcp::regrant(&kept, &role, &permissions, &can_assign, undo)?;
                Box::pin(self.carry_out(who, write)).await
            }
            Plan::Space { kind, skey, policy } => {
                let skey = skey.unwrap_or_else(|| self.clock.next());
                let made = self.space_as(who, &kind, &skey, policy).await;
                made.map_err(said)
            }
        }
    }

    /// Makes a space of `kind` at `skey` under `policy` as `who`'s group,
    /// as a group session `who`'s member asked for it would.
    async fn space_as(
        &self,
        who: &McpGrant,
        kind: &str,
        skey: &str,
        policy: Value,
    ) -> Result<Value, Error> {
        let uri = space_uri(&who.group, kind, skey);
        let (acting, _) = self.session_for(who, &uri)?;
        let made = self.create_space_as(&acting, (kind, Some(skey)), &policy);
        let made = made.await?;
        Ok(json!({ "space": made }))
    }

    /// Asks the method `nsid` with `input` as `who`'s member, as the
    /// console does: the host asking itself as them.
    async fn ask_as(
        self: &Arc<Self>,
        who: &McpGrant,
        nsid: &str,
        procedure: bool,
        input: &Value,
    ) -> Result<Value, String> {
        let cookie = self.session_cookie(&who.member, now_millis());
        let cookie = format!(
            "{}={cookie}",
            self.cookie_name(crate::console_login::COOKIE)
        );
        let path = format!("/xrpc/{nsid}");
        let request = match procedure {
            true => Request::post(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(input.to_string())),
            false => {
                let mut url = reqwest::Url::parse("http://host/").expect("a URL");
                url.set_path(&path);
                url.query_pairs_mut().extend_pairs(query_of(input));
                let at = format!("{}?{}", url.path(), url.query().unwrap_or_default());
                Request::get(at).body(Body::empty())
            }
        };
        let mut request = request.expect("a request of a path and a body");
        let value = cookie.parse().expect("a cookie is a header's value");
        request.headers_mut().insert(header::COOKIE, value);
        let res = crate::routes(self.clone()).oneshot(request).await;
        let res = res.expect("the router answers every request");
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await;
        let body: Value = bytes
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if !status.is_success() {
            let error = body["error"].as_str().unwrap_or("Error");
            let message = body["message"].as_str().unwrap_or_default();
            return Err(format!("{error}: {message}"));
        }
        Ok(body)
    }

    /// Calls `tool` with `args` as `who`, in their group: what it comes
    /// to, carried out; or why not, in the host's words.
    async fn call_as(
        self: &Arc<Self>,
        who: &McpGrant,
        tool: Tool,
        args: Value,
    ) -> Result<Value, String> {
        let planned = group_host_mcp::plan(&tool, &args, &iso(now_millis()));
        let done = match planned {
            Ok(planned) => self.carry_out(who, planned).await,
            Err(why) => Err(why),
        };
        let ok = done.is_ok();
        tracing::info!(tool = tool.name, ok, "mcp tool");
        self.stats.tool(&tool.name, ok);
        done
    }
}

/// What a tool's failure tells the model: the host's own words, as it
/// gives them, with the error's name where the host refused.
pub(crate) struct Words;

impl Policy for Words {
    fn words(&self, _tool: &atproto::mcp::Tool, error: &Error) -> String {
        error.message.clone()
    }
}

/// The tools, made once from `group_host_mcp`'s, each carried out by the
/// host it is handed, as the member a call's connection acts as.
pub(crate) fn tools() -> Tools<Words, Arc<Host>> {
    let tools = Tools::new().policy(Words);
    group_host_mcp::tools()
        .into_iter()
        .fold(tools, |tools, ours| {
            let listed = ours.listed();
            tools.own(listed, move |host: Arc<Host>, caller: Connected, args| {
                let ours = ours.clone();
                async move {
                    let who = McpGrant::of(&caller.connection);
                    let done = host.call_as(&who, ours, args).await;
                    done.map_err(|why| ToolError::Error(Error::invalid_request(why)))
                }
            })
        })
}

/// The MCP server: each message an MCP client sends, answered as the
/// member its connection acts as, in their group. Its tools' messages are
/// the kit's to answer, the rest of MCP `group_host_mcp`'s.
async fn mcp(State(host): State<Arc<Host>>, parts: Parts, body: Bytes) -> Response {
    let caller = match host.mcp.caller(&parts).await {
        Ok(caller) => caller,
        Err(denied) => return denied.into_response(),
    };
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        let said = Json(group_host_mcp::not_json());
        return (StatusCode::BAD_REQUEST, said).into_response();
    };
    let (id, result) = match group_host_mcp::read(&message) {
        Message::Answered(Some(answer)) => return Json(answer).into_response(),
        Message::Answered(None) => return StatusCode::ACCEPTED.into_response(),
        Message::List(id) => (id, host.mcp_tools.list(&caller)),
        Message::Call(id, params) => match host.mcp_tools.call(&host, &caller, params).await {
            Ok(result) => (id, result),
            Err(fault) => return fault.answer(id),
        },
    };
    Json(group_host_mcp::answered(id, result)).into_response()
}

/// The MCP clients the caller connected to a group.
pub(crate) async fn list_connected_apps(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<list_connected_apps::Params>,
) -> Result<list_connected_apps::Output, Error> {
    let group = p.group.as_str();
    group_of(&host, group)?;
    let apps = host.mcp_clients_of(group, &me)?.into_iter().map(|c| {
        list_connected_apps::AppView::new(
            c.client_id,
            c.client_name,
            Datetime::from_millis(c.created_at),
            Datetime::from_millis(c.used_at),
        )
    });
    Ok(list_connected_apps::Output::new(apps.collect()))
}

/// Disconnects an MCP client the caller connected to a group.
pub(crate) async fn revoke_connected_app(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<revoke_connected_app::Input>,
) -> Result<revoke_connected_app::Output, Error> {
    let group = input.group.as_str();
    group_of(&host, group)?;
    let disconnected = host.disconnect_mcp_client(group, &me, &input.client_id);
    disconnected.await?;
    Ok(revoke_connected_app::Output::new())
}
