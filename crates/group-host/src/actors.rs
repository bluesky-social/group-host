//! People, as the console shows them: who is asking (`getViewer`), a
//! person (`getActor`), and the groups someone is in (`getActorGroups`).

use crate::Host;
use crate::group::{members_space, meta_space};
use crate::group_api::{Caller, Member, group_of};
use crate::rbac::NS;
use crate::schema::org::atgrp::internal::defs::{ActorView, GroupViewBasic};
use crate::schema::org::atgrp::internal::{get_actor, get_actor_groups, get_viewer};
use crate::store::Store;
use crate::xrpc::internal;
use atproto::did;
use atproto::format::Did;
use atproto::lex::kept;
use atproto_server::Error;
use atproto_server::lexicon::Params;
use axum::Extension;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// Who is asking, by the console's cookie or service auth, and the other
/// accounts the browser is signed in to: nothing, for no one.
pub async fn get_viewer(
    State(host): State<Arc<Host>>,
    Extension(Caller(me)): Extension<Caller>,
    headers: HeaderMap,
) -> Result<get_viewer::Output, Error> {
    let mut out = get_viewer::Output::new();
    out.sign_up_at = Some(kept(&host.config.signup_pds)?);
    let Some(me) = me else {
        return Ok(out);
    };
    let mut actor = host.actor(kept(&me)?).await;
    actor.can_create_group = Some(host.may_found(&me)?);
    out.actor = Some(actor);
    let mut others = host.console.others(&headers).await?;
    others.retain(|did| *did != me);
    if !others.is_empty() {
        let dids = others.iter().map(String::as_str).map(kept);
        let dids: Vec<Did> = dids.collect::<Result<_, _>>()?;
        let views = futures::future::join_all(dids.into_iter().map(|d| host.actor(d)));
        out.accounts = Some(views.await);
    }
    Ok(out)
}

impl Host {
    /// A person as a view names them: their DID, and the handle their DID
    /// document names, if it can be read and is one.
    pub(crate) async fn actor(&self, did: Did) -> ActorView {
        let doc = self.identity.document_now(did.as_str()).await.ok();
        let handle = doc.as_deref().and_then(did::handle);
        let mut view = ActorView::new(did);
        view.handle = handle.and_then(|h| h.parse().ok());
        view
    }

    /// Each of `dids` that is a DID as a view names them, each read once
    /// however often it comes.
    pub(crate) async fn actor_views<'a>(
        &self,
        dids: impl IntoIterator<Item = &'a str>,
    ) -> HashMap<String, ActorView> {
        let dids: BTreeSet<&str> = dids.into_iter().collect();
        let dids = dids.into_iter().filter_map(|d| d.parse::<Did>().ok());
        let views = futures::future::join_all(dids.map(|d| self.actor(d))).await;
        let named = views.into_iter().map(|v| (v.did.to_string(), v));
        named.collect()
    }

    /// A group as a list of someone's shows it, to `viewer`, a member: its
    /// name and picture as they may read them, and how many are in it.
    fn group_view_basic(&self, group: &str, viewer: &str) -> Result<GroupViewBasic, Error> {
        let handle = group_of(self, group)?;
        let address = self.store.address(group).map_err(internal)?;
        let mut view = GroupViewBasic::new(kept(group)?, kept(&handle)?);
        view.address = Some(address.expect("a group has an address"));
        let roles = self.roles(group, viewer).map_err(internal)?;
        let meta = meta_space(group);
        if self.reads_space(&meta, &roles)? {
            let profile = self.group_record(group, &meta, &format!("{NS}.about"), "self");
            let profile = profile.map_err(internal)?.unwrap_or_default();
            view.display_name = profile["displayName"].as_str().map(String::from);
            view.avatar = profile["avatar"]["ref"]["$link"].as_str().map(String::from);
        }
        let members = self.group_records(group, &members_space(group), &format!("{NS}.membership"));
        view.member_count = Some(members.map_err(internal)?.len() as i64);
        Ok(view)
    }
}

impl Store {
    /// Whether `did` is asking to join any group here that is switched on.
    pub fn asking_anywhere(&self, did: &str) -> anyhow::Result<bool> {
        let sql = "SELECT 1 FROM join_request j WHERE j.did = ?1
                   AND NOT EXISTS (SELECT 1 FROM deactivation d WHERE d.did = j.grp) LIMIT 1";
        let found = self.conn().query_row(sql, [did], |_| Ok(()));
        Ok(rusqlite::OptionalExtension::optional(found)?.is_some())
    }
}

/// A person, as a view names them, for someone signed in: themselves, or
/// anyone the host shows, a member of one of its groups or someone asking
/// to join one; and to themselves, whether the host starts groups for them.
pub async fn get_actor(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<get_actor::Params>,
) -> Result<get_actor::Output, Error> {
    let actor = p.actor.as_str();
    let mine = actor == me;
    let shown = mine
        || !host.groups_of(actor)?.is_empty()
        || host.store.asking_anywhere(actor).map_err(internal)?;
    if !shown {
        return Err(Error::new(
            StatusCode::BAD_REQUEST,
            "ActorNotFound",
            format!("no one here by {actor}"),
        ));
    }
    let mut view = host.actor(p.actor).await;
    if mine {
        view.can_create_group = Some(host.may_found(&me)?);
    }
    Ok(view)
}

/// The groups here someone is in: every one of the caller's own, and of
/// anyone else's only those the caller is in too, a group's members being
/// its members' alone to know. By DID, a page at a time.
pub async fn get_actor_groups(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<get_actor_groups::Params>,
) -> Result<get_actor_groups::Output, Error> {
    let asked = p.actor.as_str().to_lowercase();
    let actor = match asked.starts_with("did:") {
        true => Some(asked.clone()),
        false => host.identity.resolve_handle(&asked).await.ok(),
    };
    let not_found = || Error::new(StatusCode::BAD_REQUEST, "ActorNotFound", "no such actor");
    let actor = actor.ok_or_else(not_found)?;
    // 1 to 100, as its lexicon holds it.
    let limit = p.limit as usize;
    let after = p.cursor.as_deref().unwrap_or_default();
    let mine = host.groups_of(&me)?;
    let mut theirs: Vec<String> = host
        .groups_of(&actor)?
        .into_iter()
        .filter(|g| mine.contains(g) && g.as_str() > after)
        .collect();
    theirs.sort();
    let more = theirs.len() > limit;
    theirs.truncate(limit);
    let mut groups = Vec::new();
    for group in &theirs {
        groups.push(host.group_view_basic(group, &me)?);
    }
    let mut out = get_actor_groups::Output::new(groups);
    if more {
        out.cursor = theirs.last().cloned();
    }
    Ok(out)
}
