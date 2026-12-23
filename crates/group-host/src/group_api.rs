//! The `org.atgrp.*` methods that make and read groups: starting
//! one, a group as its viewer may see it, and every group here.
//!
//! A caller is who their service auth says, for this host (`SERVICE_DID`)
//! and the method: their own PDS signs it for them.

use crate::Host;
use crate::api::invalid;
use crate::group::{Made, NewGroup, members_space, meta_space, rkey_did};
use crate::member_writes::{expanded, held};
use crate::oauth_resource::Acting;
use crate::rbac::{
    ACTIONS, Grant, NS, POLICY, actions_for, actions_of, label_writes_in, repo_collections_for,
    roles_of, scope_of,
};
use crate::schema::org::atgrp::internal::defs::{
    CollectionRef, GroupRule, GroupViewDetailed, MemberView, RoleBinding, RoleRef, RoleView,
    ScopeRef, SpaceRef as SpaceEntry, SpaceView, ViewerState,
};
use crate::schema::org::atgrp::internal::{create_group, get_group, list_members};
use crate::schema::org::atgrp::{about, role};
use crate::scopes::covers;
use crate::space_api::{service_caller, unauthorized};
use crate::store::Off;
use crate::token_writes::missing;
use crate::xrpc::internal;
use atproto::format::Did;
use atproto::lex::{kept, typed};
use atproto::space::SpaceRef;
use atproto_server::Error;
use atproto_server::lexicon::Params;
use atproto_server::methods::Sent;
use axum::Extension;
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Whether a token for `aud` is for this host: its DID, or one of its
/// services, as an OAuth app's rpc scope names it.
pub(crate) fn for_host(host: &Host, aud: &str) -> bool {
    let ours = &host.config.service_did;
    aud == ours
        || aud
            .strip_prefix(ours.as_str())
            .is_some_and(|f| f.starts_with('#'))
}

/// Who calls `lxm`: by their service auth for this host, or else the
/// console's session cookie; none without either.
pub(crate) async fn caller(
    host: &Host,
    headers: &HeaderMap,
    lxm: &str,
) -> Result<Option<String>, Error> {
    // Signed in to the console, with no other say.
    if !headers.contains_key(header::AUTHORIZATION) {
        return host.console_caller(headers).await;
    }
    let ours = |aud: Option<&str>| match aud.is_some_and(|aud| for_host(host, aud)) {
        true => Ok(()),
        false => Err(unauthorized(
            "BadJwtAudience",
            format!("a token for {}, not this host", aud.unwrap_or("no one")),
        )),
    };
    let called = service_caller(host, headers, lxm, ours).await?;
    Ok(Some(called.account().to_string()))
}

/// Who calls `lxm`, who must say.
pub(crate) async fn signed_in(
    host: &Host,
    headers: &HeaderMap,
    lxm: &str,
) -> Result<String, Error> {
    let who = caller(host, headers, lxm).await?;
    who.ok_or_else(|| unauthorized("AuthMissing", "service auth is required"))
}

/// The method a request's path names.
fn method_of(parts: &Parts) -> &str {
    atproto_server::method(parts.uri.path()).unwrap_or_default()
}

/// Who calls, if they say: [`caller`], run before the call's lexicon
/// check (`Methods::auth_first_for`), as the reference checks who calls
/// before what they sent, then taken by the handler as
/// `Extension<Caller>`.
#[derive(Clone)]
pub struct Caller(pub Option<String>);

impl FromRequestParts<Arc<Host>> for Caller {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, host: &Arc<Host>) -> Result<Self, Error> {
        let who = caller(host, &parts.headers, method_of(parts)).await?;
        Ok(Caller(who))
    }
}

/// Who calls, who must say: [`signed_in`], found first as [`Caller`] is.
#[derive(Clone)]
pub struct Member(pub String);

impl FromRequestParts<Arc<Host>> for Member {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, host: &Arc<Host>) -> Result<Self, Error> {
        let me = signed_in(host, &parts.headers, method_of(parts)).await?;
        Ok(Member(me))
    }
}

/// Who calls one of the host's own methods to act in a group: an app
/// signed in as the group (a DPoP token), or a member, by their service
/// auth or the console's cookie. Found first as [`Caller`] is; whether
/// they may is [`Doer::doing`]'s.
#[derive(Clone)]
pub enum Doer {
    Session(Box<Acting>),
    Member(String),
}

impl Doer {
    /// Who calls `lxm`, sent with HTTP `verb` to `path`.
    async fn of(
        host: &Host,
        headers: &HeaderMap,
        verb: &str,
        path: &str,
        lxm: &str,
    ) -> Result<Doer, Error> {
        let scheme = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|a| a.split_once(' '));
        if scheme.is_some_and(|(s, _)| s.eq_ignore_ascii_case("DPoP")) {
            let acting = host.acting(headers, verb, path)?;
            return Ok(Doer::Session(Box::new(acting)));
        }
        Ok(Doer::Member(signed_in(host, headers, lxm).await?))
    }

    /// The group and member, once the caller may do `action` with `lxm`
    /// in a group: a member holding it in `group`, which they must name;
    /// or an app signed in as the group, whose scope holds `rpc:lxm` and
    /// whose member holds `action` at this call, as a session's writes
    /// are checked, in the session's group, which `group`, if named, must
    /// be.
    pub(crate) fn doing(
        self,
        host: &Host,
        lxm: &str,
        group: Option<&str>,
        action: &str,
    ) -> Result<(String, String), Error> {
        let (group, me) = match self {
            Doer::Session(acting) => {
                if group.is_some_and(|g| g != acting.grant.group) {
                    return Err(forbidden("a session for another group"));
                }
                if !acting.permissions.calls(lxm, |aud| for_host(host, aud)) {
                    return Err(missing(format!("rpc:{lxm}")));
                }
                (acting.grant.group, acting.grant.member)
            }
            Doer::Member(me) => {
                let group = group.ok_or_else(|| invalid("group is required"))?;
                (group.to_string(), me)
            }
        };
        group_of(host, &group)?;
        if !host.may_do(&group, &me, action)? {
            return Err(forbidden(format!("missing {action}")));
        }
        Ok((group, me))
    }
}

impl FromRequestParts<Arc<Host>> for Doer {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, host: &Arc<Host>) -> Result<Self, Error> {
        let (verb, path) = (parts.method.as_str(), parts.uri.path());
        Doer::of(host, &parts.headers, verb, path, method_of(parts)).await
    }
}

fn forbidden(message: impl Into<String>) -> Error {
    Error::new(StatusCode::FORBIDDEN, "Forbidden", message)
}

/// Starts a group, the caller its founder and first admin.
pub async fn create_group(
    State(host): State<Arc<Host>>,
    Extension(Member(founder)): Extension<Member>,
    Sent(input): Sent<create_group::Input>,
) -> Result<create_group::Output, Error> {
    let stewards = input.stewards.into_iter().flatten();
    let new = NewGroup {
        handle: input.handle.to_string(),
        founder,
        stewards: stewards.map(|s| s.did.to_string()).collect(),
        display_name: input.display_name,
        description: input.description,
        join_policy: input.join_policy,
        meta_public_read: input.meta_public_read,
    };
    let Made { did, meta, members } = host.create_group(&new).await?;
    Ok(create_group::Output::new(
        kept(&did)?,
        kept(&meta)?,
        kept(&members)?,
    ))
}

pub(crate) fn not_found() -> Error {
    Error::new(
        StatusCode::BAD_REQUEST,
        "GroupNotFound",
        "no such group here",
    )
}

/// A group here: its handle, if `did` is one.
pub(crate) fn group_of(host: &Host, did: &str) -> Result<String, Error> {
    let account = host.store.account(did).map_err(internal)?;
    let account = account.filter(|a| a.did == did).ok_or_else(not_found)?;
    let space = host.store.space(&members_space(did)).map_err(internal)?;
    space.map(|_| account.handle).ok_or_else(not_found)
}

/// Puts in `view` what a group's about record shows of it.
fn show_about(view: &mut GroupViewDetailed, about: about::Main) {
    view.display_name = Some(about.display_name);
    view.description = about.description;
    view.website = about.website;
    view.avatar = about.avatar.map(|blob| blob.cid.to_string());
}

/// The group's rules, in its members space, in the order they are
/// presented: by `order`, then as written, then by key.
fn rules(host: &Host, group: &str) -> Result<Vec<GroupRule>, Error> {
    let mut rules = host
        .group_records(group, &members_space(group), &format!("{NS}.rule"))
        .map_err(internal)?;
    rules.sort_by(|(ak, a), (bk, b)| {
        let order = |r: &Value| r["order"].as_i64().unwrap_or(i64::MAX);
        let at = |r: &Value| r["createdAt"].as_str().unwrap_or_default().to_string();
        (order(a), at(a), ak).cmp(&(order(b), at(b), bk))
    });
    let text = |r: &Value, key: &str| r[key].as_str().map(String::from);
    let mut out = Vec::new();
    for (rkey, r) in rules {
        let mut rule = GroupRule::new(kept(&rkey)?, text(&r, "title").unwrap_or_default());
        rule.text = text(&r, "text");
        rule.created_at = text(&r, "createdAt").as_deref().map(kept).transpose()?;
        out.push(rule);
    }
    Ok(out)
}

fn base(host: &Host, did: &str, handle: &str) -> Result<GroupViewDetailed, Error> {
    let mut view = GroupViewDetailed::new(kept(did)?, kept(handle)?);
    view.address = host.store.address(did).map_err(internal)?;
    view.meta = Some(kept(&meta_space(did))?);
    view.members = Some(kept(&members_space(did))?);
    view.domain = host.store.domain(did).map_err(internal)?;
    Ok(view)
}

fn roles_named(roles: impl IntoIterator<Item = impl Into<String>>) -> Vec<RoleRef> {
    roles.into_iter().map(|r| RoleRef::new(r.into())).collect()
}

/// The permissions a role's editor offers that holders of `roles` hold
/// enough of to give, as a role write asks: each action's, then the
/// group's permission sets but `authManageAdmin`, which is
/// `group.configure`'s.
fn grantable(grants: &[Grant], roles: &[String], group: &str) -> Vec<ScopeRef> {
    let held = held(grants, roles);
    let sets = ["authManageBasic", "authManageMembers", "authModerate"]
        .map(|s| format!("include:{NS}.{s}"));
    let offered = ACTIONS.iter().filter_map(|a| scope_of(a)).chain(sets);
    offered
        .filter(|s| expanded(s).iter().all(|x| covers(&held, x, group)))
        .map(ScopeRef::new)
        .collect()
}

/// Actions, as a view lists them.
fn listed_actions(actions: &BTreeSet<&'static str>) -> Vec<String> {
    actions.iter().map(|a| a.to_string()).collect()
}

/// One group in full, as the caller may see it: what its meta space
/// holds for whoever may read it, its rules and labels for whoever may
/// read its members space, the caller's own standing, and for a member,
/// how many are in it, its roles and spaces. To no one signed in, only its
/// DID and handle, whatever its meta space's policy says.
pub async fn get_group(
    State(host): State<Arc<Host>>,
    Extension(Caller(me)): Extension<Caller>,
    Params(p): Params<get_group::Params>,
) -> Result<get_group::Output, Error> {
    let group = p.group.as_str();
    let handle = group_of(&host, group)?;
    let Some(me) = me else {
        let anyone = GroupViewDetailed::new(p.group.clone(), kept(&handle)?);
        return Ok(get_group::Output::new(anyone));
    };
    // Off: nothing in it is read, by members either. Still answered, saying
    // why, and telling a steward of when it was switched off so, to find
    // the switch.
    if let Some(off) = host.off(group)? {
        let mut view = base(&host, group, &handle)?;
        let mut viewer = ViewerState::new(false, Vec::new(), Vec::new());
        if off == Off::TakenDown {
            view.taken_down = Some(true);
        }
        if let Some(off) = host.deactivation(group)? {
            view.deactivated = Some(true);
            viewer.steward = Some(off.stewards.contains(&me));
        }
        view.viewer = Some(viewer);
        return Ok(get_group::Output::new(view));
    }
    let record = |space: &str, collection: &str, rkey: &str| {
        host.group_record(group, space, &format!("{NS}.{collection}"), rkey)
            .map_err(internal)
    };
    let (meta, members) = (meta_space(group), members_space(group));
    let roles = host.roles(group, &me).map_err(internal)?;
    let reads = |space: &str| host.reads_space(space, &roles);
    let reads_meta = reads(&meta)?;
    let reads_members = reads(&members)?;
    let granted = host.role_grants(group).map_err(internal)?;
    let actions = actions_for(&granted, &roles, group);

    let mut view = base(&host, group, &handle)?;
    if reads_meta {
        if let Some(about) = record(&meta, "about", "self")? {
            show_about(&mut view, typed(about)?);
        }
        let config = record(&meta, "config", "self")?.unwrap_or_default();
        view.join_policy = config["joinPolicy"].as_str().map(String::from);
    }
    if reads_members {
        view.rules = Some(rules(&host, group)?);
        let labeler = record(&members, "labeler", "self")?.unwrap_or_default();
        let labels = &labeler["policies"]["labelValueDefinitions"];
        view.labels = Some(match labels.is_array() {
            true => typed(labels.clone())?,
            false => Vec::new(),
        });
    }
    let member = !roles.is_empty();
    let mut viewer = ViewerState::new(member, roles_named(roles.clone()), listed_actions(&actions));
    if member {
        viewer.accepted = Some(accepted(&host, &members, &me).map_err(internal)?);
        viewer.grantable = Some(grantable(&granted, &roles, group));
        viewer.label_spaces = Some(label_spaces(&host, group, &roles, &granted)?);
    }
    // Their own request, while it waits.
    let asked = host.store.asked(group, &me).map_err(internal)?;
    if let Some(request) = asked.filter(|_| !member) {
        viewer.request = Some(crate::group_join::join_request(&request)?);
    }
    view.viewer = Some(viewer);
    if !reads_members {
        return Ok(get_group::Output::new(view));
    }
    let records = |collection: &str| {
        host.group_records(group, &members, &format!("{NS}.{collection}"))
            .map_err(internal)
    };
    view.member_count = Some(records("membership")?.len() as i64);
    let mut out = get_group::Output::new(view);
    let mut role_views = Vec::new();
    for (key, r) in records("role")? {
        let r: role::Main = typed(r)?;
        let mut role = RoleView::new(key);
        role.name = r.display_name;
        role.description = r.description;
        role.bot = r.bot;
        role.default = r.default;
        role_views.push(role);
    }
    out.roles = Some(role_views);
    let bindings = granted.iter().map(|g| {
        let one = std::slice::from_ref(&g.role);
        let (role, can_assign) = (g.role.clone(), roles_named(g.can_assign.clone()));
        let mut binding = RoleBinding::new(
            role,
            listed_actions(&actions_for(&granted, one, group)),
            can_assign,
        );
        let collections = repo_collections_for(&granted, one).into_iter();
        binding.repo_collections = Some(collections.map(CollectionRef::new).collect());
        let permissions = g.permissions.iter().map(|s| {
            let mut scope = ScopeRef::new(s.clone());
            scope.actions = Some(listed_actions(&actions_of(std::slice::from_ref(s), group)));
            scope
        });
        binding.permissions = Some(permissions.collect());
        binding
    });
    out.bindings = Some(bindings.collect());
    let mut spaces = Vec::new();
    // The meta and members spaces, then those in its index, in its order,
    // then those left out of it to whoever reads them; each with its
    // policy, to whoever reads the space. `unlisted` means nothing in the
    // meta and members spaces' policies.
    let own = [meta.clone(), members.clone()];
    let mut uris = own.to_vec();
    let indexed = records("space")?.into_iter();
    let indexed = indexed.filter_map(|(_, e)| e["space"].as_str().map(String::from));
    let rest = host.store.spaces_of(group).map_err(internal)?;
    for uri in indexed.chain(rest) {
        if !uris.contains(&uri) {
            uris.push(uri);
        }
    }
    for uri in uris {
        let kept_space = host.hosted_space(&uri)?;
        let readable = reads(&uri)?;
        // One under atproto's policies is in no index: shown to its readers.
        let own_policy = kept_space.policy["$type"] == POLICY;
        let unlisted = kept_space.policy["unlisted"] == true || !own_policy;
        if unlisted && !readable && !own.contains(&uri) {
            continue;
        }
        let kind = SpaceRef::parse(&uri).expect("a space the host keeps").kind;
        let mut space = SpaceView::new(kept(&uri)?, kept(&kind)?);
        // Its policy, if it is the host's own, which the view describes.
        if readable && own_policy {
            space.policy = Some(typed(kept_space.policy)?);
        }
        spaces.push(space);
    }
    out.spaces = Some(spaces);
    // The requests waiting, for one who may admit them.
    if actions.contains("admit") {
        let waiting = host.store.asking(group, None, 100).map_err(internal)?;
        let actors = host
            .actor_views(waiting.iter().map(|r| r.did.as_str()))
            .await;
        let mut requests = Vec::new();
        for r in &waiting {
            let mut request = crate::group_join::join_request(r)?;
            request.actor = actors.get(&r.did).cloned();
            requests.push(request);
        }
        out.join_requests = Some(requests);
    }
    Ok(out)
}

/// A group's members, each with their roles, to one who may read its
/// members space: a page at a time, in the order of their DIDs (the keys
/// of their memberships), those after `cursor`; with `q`, only those
/// whose handle or DID holds it, in any case. The cursor is there while
/// more are.
pub async fn list_members(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<list_members::Params>,
) -> Result<list_members::Output, Error> {
    let group = p.group.as_str();
    group_of(&host, group)?;
    let members = members_space(group);
    let roles = host.roles(group, &me).map_err(internal)?;
    if !host.reads_space(&members, &roles)? {
        let closed = "only those who may read its members space see them";
        return Err(Error::new(StatusCode::FORBIDDEN, "Forbidden", closed));
    }
    let limit = usize::try_from(p.limit).expect("the lexicon bounds it");
    let after = p.cursor.unwrap_or_default();
    let q = p.q.map(|q| q.trim().to_lowercase()).unwrap_or_default();
    let memberships = host
        .group_records(group, &members, &format!("{NS}.membership"))
        .map_err(internal)?;
    let left: Vec<(String, Value)> = memberships
        .into_iter()
        .filter(|(rkey, _)| *rkey > after)
        .collect();
    // Named by their documents a page and one more at a time, each page
    // read at once rather than in turn, until a page and one are found.
    let mut found: Vec<(String, MemberView)> = Vec::new();
    for some in left.chunks(limit + 1) {
        let dids = some.iter().map(|(k, _)| kept::<Did>(&rkey_did(k)));
        let dids = dids.collect::<Result<Vec<_>, _>>()?;
        let actors = futures::future::join_all(dids.into_iter().map(|d| host.actor(d))).await;
        for ((rkey, m), actor) in some.iter().zip(actors) {
            let handle = actor.handle.as_ref().map(|h| h.as_str().to_lowercase());
            let did = actor.did.as_str().to_lowercase();
            if did.contains(&q) || handle.unwrap_or_default().contains(&q) {
                found.push((
                    rkey.clone(),
                    MemberView::new(actor, roles_named(roles_of(m))),
                ));
            }
        }
        if found.len() > limit {
            break;
        }
    }
    let more = found.len() > limit;
    found.truncate(limit);
    let cursor = found.last().filter(|_| more).map(|(last, _)| last.clone());
    let mut out = list_members::Output::new(found.into_iter().map(|(_, v)| v).collect());
    out.cursor = cursor;
    Ok(out)
}

/// Whether `did` has written their own confirmation in the members space:
/// their repo there holds anything.
fn accepted(host: &Host, members: &str, did: &str) -> anyhow::Result<bool> {
    let empty = atproto::space::LtHash::default().digest();
    let writers = host.store.writers(members, None, u32::MAX)?;
    Ok(writers.iter().any(|w| w.did == did && w.data != empty))
}

/// The spaces of `group`'s where a holder of `roles` may write a label as
/// it, by their roles' scopes across the group or the space's policy.
fn label_spaces(
    host: &Host,
    group: &str,
    roles: &[String],
    grants: &[Grant],
) -> Result<Vec<SpaceEntry>, Error> {
    let spaces = host.store.spaces_of(group).map_err(internal)?;
    let mut out = Vec::new();
    for uri in spaces {
        let policy = host.policy(&uri).map_err(internal)?;
        let policy = policy.expect("a space the group has");
        if label_writes_in(grants, roles, &policy).contains("create") {
            out.push(SpaceEntry::new(kept(&uri)?));
        }
    }
    Ok(out)
}
