//! Other apps' lexicons: their permission sets, as an app signing in as a
//! group asks for one
//! (`include:social.grain.authFull?aud=did:web:grain.social%23grain_appview`),
//! what a kind of record an app wrote as the group is, as its lexicon
//! describes it, and what a type of space an app asks for is called. Each
//! is resolved as atproto publishes lexicons
//! (`atproto_client::lexicon`): the TXT record `_lexicon.<authority>`,
//! asked of the DNS servers `DNS_SERVERS` names, names a DID, and that
//! DID's repo, at its PDS, holds the lexicon as the record
//! `com.atproto.lexicon.schema/<nsid>`, its proof checked against the
//! DID's key. A lexicon read, or found missing, is kept a while.
//!
//! What an include gives is what atproto's permissions give of one
//! (`scope::Include::expand`): its `repo` permissions' collections and
//! its `rpc` permissions' methods, within the set's own namespace
//! (`social.grain.` of `social.grain.authFull`), an `rpc` one's audience
//! the include's where it inherits it (`inheritAud`), and none that names
//! an audience but `*`; a scope here for each collection or method; and
//! its `space` permissions, each a scope as it is, which a group's
//! session has as far as its member's roles reach (`oauth_scope`).

use crate::Host;
use crate::lexicons::lexicons;
use crate::rbac::NS;
use atproto::scope::{Include, Repo, Rpc, Scope};
use atproto_client::lexicon;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The sets an app asked for, each its lexicon, by the `include:` scope
/// that asked for it.
pub type Sets = BTreeMap<String, Arc<Value>>;

/// The `include:` scope `scope` is, if it is of another app's set.
pub fn include(scope: &str) -> Option<Include> {
    match Scope::parse(scope) {
        Scope::Include(i) if !i.nsid.starts_with(&format!("{NS}.")) => Some(i),
        _ => None,
    }
}

/// The scopes the `include:` scope `scope` gives of `set`, its lexicon,
/// as atproto expands one: a scope for each collection or method.
pub fn included(scope: &str, set: &Value) -> Vec<String> {
    let include = include(scope).expect("an include of another app's set");
    let granted = include.expand(set).unwrap_or_default();
    let each = |s: Scope| -> Vec<Scope> {
        match s {
            Scope::Repo(r) => r
                .collections
                .iter()
                .map(|c| {
                    let collections = vec![c.clone()];
                    Scope::Repo(Repo {
                        collections,
                        actions: r.actions.clone(),
                    })
                })
                .collect(),
            Scope::Rpc(r) => r
                .lxms
                .iter()
                .map(|m| {
                    let lxms = vec![m.clone()];
                    Scope::Rpc(Rpc {
                        lxms,
                        aud: r.aud.clone(),
                    })
                })
                .collect(),
            s => vec![s],
        }
    };
    granted
        .into_iter()
        .flat_map(each)
        .map(|s| s.to_string())
        .collect()
}

impl Host {
    /// The sets of other apps `requested` asks for that resolve.
    pub async fn permission_sets(&self, requested: &[String]) -> Sets {
        let mut sets = Sets::new();
        for scope in requested {
            let Some(include) = include(scope) else {
                continue;
            };
            if let Some(set) = self.permission_set(&include.nsid).await {
                sets.insert(scope.clone(), set);
            }
        }
        sets
    }

    /// The set `nsid`'s lexicon, if it is one.
    async fn permission_set(&self, nsid: &str) -> Option<Arc<Value>> {
        let lexicon = self.lexicon(nsid).await?;
        let set = lexicon["defs"]["main"]["type"] == "permission-set";
        set.then_some(lexicon)
    }

    /// What the kind of record `collection`, another app's, is, as its
    /// lexicon says: its main def's description, or else the lexicon's
    /// own. None for one of this host's.
    pub async fn lexicon_description(&self, collection: &str) -> Option<String> {
        let theirs = Some(collection).filter(|c| !c.starts_with(&format!("{NS}.")));
        let lexicon = self.lexicon(theirs?).await?;
        let main = lexicon["defs"]["main"]["description"].as_str();
        let said = main.or(lexicon["description"].as_str())?;
        Some(said.into())
    }

    /// The space type `nsid` as its lexicon declares it, this host's own
    /// or another app's: what it is called, and the collections a scope
    /// for it that names none writes
    /// (`org.atgrp.internal.getAuthorization#space`). None unless its
    /// lexicon is a space's.
    pub async fn space_declaration(&self, nsid: &str) -> Option<Value> {
        let theirs;
        let main = match lexicons().def(nsid) {
            Some(own) => own,
            None => {
                theirs = self.lexicon(nsid).await?;
                &theirs["defs"]["main"]
            }
        };
        let space = Some(main).filter(|m| m["type"] == "space")?;
        let collections = space["collections"].as_array().into_iter().flatten();
        let collections: Vec<Value> = collections
            .filter_map(Value::as_str)
            .map(|c| json!({"collection": c}))
            .collect();
        let title = space["title"].as_str();
        let mut out: Map<String, Value> = title
            .map(|t| ("title".into(), t.into()))
            .into_iter()
            .collect();
        out.insert("nsid".into(), nsid.into());
        out.insert("collections".into(), collections.into());
        Some(out.into())
    }

    /// The lexicon `nsid`, kept or resolved now.
    async fn lexicon(&self, nsid: &str) -> Option<Arc<Value>> {
        let lexicon = self.lexicons.resolve(nsid).await;
        let failed = |e: &lexicon::Error| tracing::info!(nsid, error = %e, "no lexicon");
        lexicon.inspect_err(failed).ok()
    }
}
