//! An account that already exists on the network, on any server and made
//! with any app, moved here to become a group. It keeps its DID, so
//! whoever follows it, and whatever points at it, still does.
//!
//! This is atproto's account migration, with the group made at the end.
//! The person moving it signs in to it where it lives and asks its server
//! for two things: a `createAccount` service token for this host, the
//! account's own word that it hands its DID over; and, once the copy is
//! made, a PLC operation naming this host, which its server signs when the
//! account's owner confirms it.
//!
//! - `checkImport`: what a move would make of it, before anything moves.
//! - `importAccount`: the token → the account here, switched off, with
//!   keys of its own, its repo and files copied and checked against its
//!   key; and what the PLC operation should name: the rotation keys its
//!   owner keeps, ahead of this host's.
//! - `completeImport`: the signed operation → sent to the directory, the
//!   account switched on, and its group made, run by whoever moved it.
//!
//! A move is kept from its first write here ([`Pending`]), so one that is
//! cut short, its caller gone or the host stopped, is whoever started
//! it's to start over; and one copy of an account runs at a time
//! ([`Copying`]), so starting over never undoes one still under way.
//!
//! Only a did:plc account: a did:web one is repointed on its own domain.
//! The old server keeps its copy until its owner deletes it there; once
//! the DID names this host, the network reads the account here.
//!
//! Its spaces come with it, by `importAccountSpace` (`import_space.rs`),
//! while the move is pending.

use crate::Host;
use crate::api::{ANSWER_AT_MOST, REPO_AT_MOST, invalid};
use crate::copies::Copying;
use crate::group::NewGroup;
use crate::group_api::{Member, for_host};
use crate::import_space::keeps;
use crate::migration::{creds, repo_writes, take_in};
use crate::repo::{Asked, Write};
use crate::schema::org::atgrp::internal::defs::KeyRef;
use crate::schema::org::atgrp::internal::{check_import, complete_import, import_account};
use crate::store::{Account, Store};
use crate::time::now_millis;
use crate::xrpc::internal;
use anyhow::Result;
use atproto::lex::typed;
use atproto::plc::Signed;
use atproto::service_auth;
use atproto::{Cid, PublicKey, did};
use atproto_client::service_auth::{Error as Unverified, verify_with};
use atproto_client::sync;
use atproto_client::xrpc::{Error as Call, Xrpc};
use atproto_server::Error;
use atproto_server::lexicon::Params;
use atproto_server::methods::Sent;
use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use futures::StreamExt;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::fmt::Display;
use std::sync::Arc;

/// The method an account's token for moving here is for.
const CREATE_ACCOUNT: &str = "com.atproto.server.createAccount";
/// What an account's server says of itself.
const DESCRIBE_SERVER: &str = "com.atproto.server.describeServer";
/// The longest name and description a group's profile holds, in
/// characters: no more graphemes than its lexicon lets it have, and so no
/// more bytes.
const NAME_MAX: usize = 64;
const DESCRIPTION_MAX: usize = 2000;

fn refused(error: &'static str, message: impl Into<String>) -> Error {
    Error::new(StatusCode::BAD_REQUEST, error, message)
}

/// The account's server, unreachable or refusing.
fn upstream(why: impl Display) -> Error {
    Error::new(
        StatusCode::BAD_GATEWAY,
        "UpstreamFailure",
        format!("the account's server: {why}"),
    )
}

pub(crate) fn not_plc() -> Error {
    refused(
        "NotPlc",
        "only a did:plc account can move here: a did:web one is repointed on its own domain",
    )
}

/// An account's move here, started and not yet finished.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub founder: String,
    pub display_name: String,
    pub description: Option<String>,
    /// The rotation keys its DID keeps, highest ranked first, ahead of
    /// this host's.
    pub keep_keys: Vec<String>,
    /// Whether its copy is whole, and waits on its server's operation.
    pub copied: bool,
}

impl Pending {
    /// Whether it is `me`'s, copied whole, and so theirs to finish.
    pub(crate) fn waits_for(&self, me: &str) -> bool {
        self.copied && self.founder == me
    }
}

/// A move begun: its account here, switched off and empty, held as being
/// copied, with what it is to be and the keys it keeps.
pub(crate) struct Begun {
    pub(crate) copying: Copying,
    pub(crate) plan: Plan,
    account: Account,
    keep: Vec<String>,
}

impl Store {
    /// Keeps word that `founder` is moving `did` here, keeping `keep_keys`
    /// on it, before its copy is made.
    pub fn start_import(
        &self,
        did: &str,
        founder: &str,
        keep_keys: &[String],
        now: i64,
    ) -> Result<()> {
        let sql =
            "INSERT INTO account_import (did, founder, display_name, created_at, copied, keep_keys)
                   VALUES (?1, ?2, '', ?3, 0, ?4)";
        let keep = serde_json::to_string(keep_keys)?;
        self.conn().execute(sql, params![did, founder, now, keep])?;
        Ok(())
    }

    /// Keeps what the group `did`'s move here makes is to be called.
    pub fn name_import(&self, did: &str, name: &str, description: Option<&str>) -> Result<()> {
        let sql = "UPDATE account_import SET display_name = ?2, description = ?3 WHERE did = ?1";
        self.conn().execute(sql, params![did, name, description])?;
        Ok(())
    }

    /// `did`'s copy here is whole.
    pub fn import_copied(&self, did: &str) -> Result<()> {
        let sql = "UPDATE account_import SET copied = 1 WHERE did = ?1";
        self.conn().execute(sql, [did])?;
        Ok(())
    }

    /// `did`'s move here, if one is started and not finished.
    pub fn pending_import(&self, did: &str) -> Result<Option<Pending>> {
        let sql = "SELECT founder, display_name, description, copied, keep_keys FROM account_import WHERE did = ?1";
        let conn = self.conn();
        let found = conn.query_row(sql, [did], |r| {
            let pending = Pending {
                founder: r.get(0)?,
                display_name: r.get(1)?,
                description: r.get(2)?,
                copied: r.get(3)?,
                keep_keys: Vec::new(),
            };
            Ok((pending, r.get::<_, String>(4)?))
        });
        let Some((mut pending, keep)) = found.optional()? else {
            return Ok(None);
        };
        pending.keep_keys = serde_json::from_str(&keep)?;
        Ok(Some(pending))
    }

    /// `did`'s move here, finished.
    pub fn end_import(&self, did: &str) -> Result<()> {
        let sql = "DELETE FROM account_import WHERE did = ?1";
        self.conn().execute(sql, [did])?;
        Ok(())
    }

    /// The account whose address here is `address`.
    pub fn addressed(&self, address: &str) -> Result<Option<String>> {
        let sql = "SELECT did FROM address WHERE address = lower(?1)";
        let found = self.conn().query_row(sql, [address], |r| r.get(0));
        Ok(found.optional()?)
    }
}

/// A handle's first label as an address's label here: its letters,
/// digits and dashes, lowercased, each run of anything else a dash.
pub fn label_of(handle: &str) -> String {
    let first = handle.split('.').next().unwrap_or_default();
    let mut label = String::new();
    for c in first.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            label.push(c);
        } else if !label.ends_with('-') {
            label.push('-');
        }
    }
    let label: String = label.trim_start_matches('-').chars().take(63).collect();
    label.trim_end_matches('-').to_string()
}

/// Whether `handle` is `domain` or under it, a leading dot or not.
fn under(handle: &str, domain: &str) -> bool {
    let domain = domain.trim_start_matches('.');
    handle == domain || handle.ends_with(&format!(".{domain}"))
}

/// What a move here would make of an account.
pub(crate) struct Plan {
    /// Its server, and the key its repo is signed with there.
    pds: String,
    key: PublicKey,
    /// The handle it has now.
    from: Option<String>,
    label: String,
    pub(crate) address: String,
    pub(crate) handle: String,
    keeps: bool,
    /// Why it cannot have that address, or that handle.
    refused: Option<Error>,
}

impl Host {
    /// What moving `did` here would make of it: its handle kept if it is
    /// a domain of its own that still names it, otherwise its address,
    /// which takes its handle's first label, or `asked`'s.
    async fn plan_import(&self, did: &str, asked: Option<&str>) -> Result<Plan, Error> {
        if !did.starts_with("did:plc:") {
            return Err(not_plc());
        }
        let doc = self.identity.document_now(did).await;
        let doc = doc.map_err(|e| invalid(format!("could not resolve {did}: {e:#}")))?;
        let (Ok(key), Some(pds)) = (did::signing_key(&doc), did::pds(&doc)) else {
            return Err(invalid(format!("{did} names no key, or no server")));
        };
        let from = did::handle(&doc);
        let label = label_of(asked.or(from.as_deref()).unwrap_or_default());
        let address = format!("{label}{}", self.config.handle_domain);
        let keeps = match &from {
            Some(h) => self.keeps_own(did, h, &pds).await,
            None => false,
        };
        let handle = match (&from, keeps) {
            (Some(h), true) => h.clone(),
            _ => address.clone(),
        };
        let refused = if label.is_empty() {
            Some(refused(
                "InvalidHandle",
                "an address of letters, digits and dashes",
            ))
        } else if self.reserved_address(&address) {
            Some(refused(
                "HandleNotAvailable",
                format!("{address} is reserved on this host"),
            ))
        } else if self.held(&address, did)? || (keeps && self.held(&handle, did)?) {
            Some(refused(
                "HandleNotAvailable",
                format!("{address} or {handle} is taken on this host"),
            ))
        } else {
            None
        };
        Ok(Plan {
            pds,
            key,
            from,
            label,
            address,
            handle,
            keeps,
            refused,
        })
    }

    /// Whether `name`, a handle or an address, is another account's than
    /// `did`'s here: an earlier move of `did` holds nothing that counts.
    pub(crate) fn held(&self, name: &str, did: &str) -> Result<bool, Error> {
        let by_handle = self.store.account(name).map_err(internal)?;
        let by_address = self.store.addressed(name).map_err(internal)?;
        let theirs = by_handle.map(|a| a.did).or(by_address);
        Ok(theirs.is_some_and(|d| d != did))
    }

    /// Whether `did` keeps `handle` here: a domain of its own, which
    /// neither this host nor its server at `pds` gives out (as
    /// bsky.social gives out its own), that still names it.
    async fn keeps_own(&self, did: &str, handle: &str, pds: &str) -> bool {
        if handle == "handle.invalid" || under(handle, &self.config.handle_domain) {
            return false;
        }
        // A server that cannot say which domains it gives out may give out
        // this one: the handle is not kept on a guess.
        let at = Xrpc::new(self.guarded.clone(), pds).at_most(ANSWER_AT_MOST);
        let described = at.query::<Value>(DESCRIBE_SERVER, &[], None).await;
        let Ok(described) = described else {
            return false;
        };
        let domains = described["availableUserDomains"].as_array();
        let theirs = domains.into_iter().flatten().filter_map(Value::as_str);
        if theirs.into_iter().any(|d| under(handle, d)) {
            return false;
        }
        self.names(handle, did).await
    }

    /// Every file the account held as `copying` has at `at`, its server,
    /// copied four at a time, and counted as it goes: how many came. One
    /// its server lists but no longer has, or sends as other than it is,
    /// is left out, as a file deleted there is: it is lost there already.
    /// Any other that does not come stops the move before anything of the
    /// account's moves, all its files said: one larger than this host
    /// keeps (`BlobTooLarge`), or one its server failed to send
    /// (`UpstreamFailure`).
    async fn copy_blobs(&self, copying: &Copying, at: &Xrpc) -> Result<usize, Error> {
        let did = copying.did.as_str();
        let listing = sync::list_blobs(at, did).all().await;
        let cids = listing.map_err(|e| upstream(format!("listBlobs: {e}")))?;
        copying.step("files", cids.len());
        let most = self.config.blob_upload_limit as usize;
        let at = &at.clone().at_most(most);
        let copies: Vec<_> = cids
            .iter()
            .map(|cid| async move {
                let came = self.copy_blob(did, at, cid).await;
                copying.one_done();
                came
            })
            .collect();
        let copies = futures::stream::iter(copies).buffer_unordered(4);
        let copied: Vec<Result<bool, Error>> = copies.collect().await;
        let (mut kept, mut failed) = (0, Vec::new());
        for c in copied {
            match c {
                Ok(came) => kept += usize::from(came),
                Err(e) => failed.push(e),
            }
        }
        let Some(first) = failed.first() else {
            return Ok(kept);
        };
        let (n, of) = (failed.len(), cids.len());
        let said = format!(
            "{n} of the account's {of} files did not come; the first: {}",
            first.message
        );
        Err(Error::new(first.status, first.error.clone(), said))
    }

    /// The file `cid` of `did`'s, from `at`, kept: whether it came, or was
    /// lost there already; or why it did not come.
    async fn copy_blob(&self, did: &str, at: &Xrpc, cid: &str) -> Result<bool, Error> {
        let read = match Cid::parse(cid) {
            Ok(parsed) => sync::get_blob(at, did, &parsed).await,
            Err(e) => Err(sync::Error::Invalid(e.to_string())),
        };
        let lost = |e: &sync::Error| match e.xrpc() {
            Some(r) => r.status == 404 || r.error == "BlobNotFound",
            None => matches!(e, sync::Error::Invalid(_)),
        };
        match read {
            Ok(blob) => {
                let mime = blob.mime_type.unwrap_or_default();
                self.upload_blob(did, &blob.bytes, &mime)?;
                Ok(true)
            }
            Err(e) if lost(&e) => {
                tracing::warn!(did, cid, error = %e, "left out a file its server no longer has whole");
                Ok(false)
            }
            Err(sync::Error::Xrpc(Call::TooLong { at_most, .. })) => Err(refused(
                "BlobTooLarge",
                format!("{cid} is larger than the {at_most} bytes this host keeps"),
            )),
            Err(e) => Err(upstream(format!("getBlob {cid}: {e}"))),
        }
    }

    /// The files and repo of the account held as `copying`, copied from
    /// its server and checked against its key, into its account here,
    /// switched off: how many records and files, and its profile. A record
    /// this host would not keep (one not of its collection's type) is left
    /// out.
    async fn copy(&self, copying: &Copying, plan: &Plan) -> Result<(usize, usize, Value), Error> {
        let did = copying.did.as_str();
        let at = Xrpc::new(self.reading.clone(), &plan.pds).at_most(ANSWER_AT_MOST);
        // Its files first: its records hold them.
        let blobs = self.copy_blobs(copying, &at).await?;
        copying.step("records", 0);
        let at = at.at_most(REPO_AT_MOST);
        let writes = match repo_writes(&at, did, &plan.key).await {
            Ok(writes) => writes,
            Err(sync::Error::Invalid(_)) => {
                return Err(refused(
                    "InvalidRepo",
                    "its repo is not the account's, signed and whole",
                ));
            }
            Err(e) => return Err(upstream(format!("getRepo: {e}"))),
        };
        let total = writes.len();
        let writes: Vec<Write> = writes.into_iter().filter(keeps).collect();
        let left = total - writes.len();
        tracing::info!(did, left, "records this host would not keep, left out");
        let profile = writes.iter().find_map(|w| match w {
            Write::Create {
                collection, value, ..
            } if collection == "app.bsky.actor.profile" && w.path().1 == "self" => {
                Some(value.clone())
            }
            _ => None,
        });
        let copied = Asked {
            off: true,
            copied: true,
            ..Asked::default()
        };
        if !writes.is_empty() {
            self.write_asked(did, &writes, &copied)?;
        }
        Ok((writes.len(), blobs, profile.unwrap_or_default()))
    }
}

/// The account a token is the word of, for moving it here: its own
/// token, signed with its key, for this host and `createAccount`.
pub(crate) async fn proof(host: &Host, jwt: &str) -> Result<String, Error> {
    let bad = |why: &str| refused("InvalidToken", format!("not the account's token: {why}"));
    let (_, claims) = service_auth::parts(jwt).map_err(|e| bad(e.message()))?;
    let did = claims.account().to_string();
    if !did.starts_with("did:plc:") {
        return Err(not_plc());
    }
    let now = (now_millis() / 1000) as u64;
    let ours = |aud: &str| for_host(host, aud);
    let checked = verify_with(&host.identity, jwt, ours, CREATE_ACCOUNT, now).await;
    checked.map_err(|e| match e {
        Unverified::Unresolved { did, error } => {
            invalid(format!("could not resolve {did}: {error}"))
        }
        e => bad(&e.to_string()),
    })?;
    Ok(did)
}

/// What moving an account here would make of it, before anything moves.
/// One refused for an address that gives no label names no handle,
/// address or label: none would be one.
pub async fn check_import(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<check_import::Params>,
) -> Result<check_import::Output, Error> {
    let did = p.did.as_str();
    let plan = host.plan_import(did, p.address.as_deref()).await?;
    let mut out = json!({
        "did": did,
        "keeps": plan.keeps,
        "pds": plan.pds,
    });
    if !plan.label.is_empty() {
        out["handle"] = json!(plan.handle);
        out["address"] = json!(plan.address);
        out["label"] = json!(plan.label);
    }
    // The rotation keys on it now, for its owner to keep or not.
    let keys = host.other_keys(did).await?;
    let keys = keys.iter().map(|key| json!({ "key": key }));
    out["otherKeys"] = keys.collect();
    // What its operation should name, again, for whoever is moving it.
    let pending = host.store.pending_import(did).map_err(internal)?;
    if let Some(pending) = pending.filter(|p| p.waits_for(&me)) {
        let account = host.store.account(did).map_err(internal)?;
        let account = account.expect("a move's account");
        out["recommendedCreds"] = creds(&host, &account, &pending.keep_keys);
    }
    if let Some(from) = &plan.from {
        out["from"] = json!(from);
    }
    if let Some(e) = &plan.refused {
        out["refused"] = json!({"error": e.error, "message": e.message});
    }
    Ok(typed(out)?)
}

/// Starts moving an account here: its token checked, the account made
/// here switched off with keys of its own, its repo and files copied.
/// Started again by whoever started it, what the first start copied goes.
pub async fn import_account(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<import_account::Input>,
) -> Result<import_account::Output, Error> {
    let address = input.address.as_deref();
    let keep = kept(input.keep_keys);
    let did = proof(&host, &input.service_jwt).await?;
    let begun = host.begin_import(&me, did, address, &keep).await?;
    let did = begun.copying.did.as_str();
    let started = host.copy_begun(&begun).await;
    // Nothing half copied stays.
    let started = started.inspect_err(|_| host.forget(did))?;
    let whole = host.store.import_copied(did);
    whole.map_err(internal)?;
    Ok(typed(started)?)
}

/// The keys a caller asks to keep, as a move's methods take them.
pub(crate) fn kept(asked: Option<Vec<KeyRef>>) -> Vec<String> {
    let asked = asked.unwrap_or_default().into_iter();
    asked.map(|k| k.key.to_string()).collect()
}

impl Host {
    /// Holds `did` as being copied here, until what this answers is
    /// dropped: refused while a copy of it is under way.
    pub(crate) fn copying(&self, did: &str) -> Result<Copying, Error> {
        let held = self.copies.hold(did);
        held.ok_or_else(|| {
            refused(
                "Copying",
                "that account is being copied here already: wait for it to end",
            )
        })
    }

    /// The rotation keys on `did` now but this host's, highest ranked
    /// first; none of one that is ended.
    pub(crate) async fn other_keys(&self, did: &str) -> Result<Vec<String>, Error> {
        let ours = self.secrets.rotation.public().did_key();
        let mut keys = match self.plc.last_op(did).await.map_err(internal)? {
            Signed::Update { op, .. } => op.rotation_keys,
            Signed::Tombstone { .. } => Vec::new(),
        };
        keys.retain(|k| *k != ours);
        Ok(keys)
    }

    /// `asked`, the keys to keep on `did`, ranked as they are there now.
    async fn keys_kept(&self, did: &str, asked: &[String]) -> Result<Vec<String>, Error> {
        let mut keys = self.other_keys(did).await?;
        if let Some(unknown) = asked.iter().find(|k| !keys.contains(k)) {
            let why = format!("{unknown} is not on the account's DID, so it cannot be kept");
            return Err(refused("UnknownKey", why));
        }
        keys.retain(|k| asked.contains(k));
        Ok(keys)
    }

    /// Begins moving `did`, an account whose word it is ([`proof`]), here,
    /// for `me`, at `address` if asked, keeping `keep` of its rotation
    /// keys: all that can refuse it before it is copied, and its account
    /// here, switched off, for [`Host::copy_begun`] to fill. The caller
    /// says once its copy is whole (`import_copied`).
    pub(crate) async fn begin_import(
        &self,
        me: &str,
        did: String,
        address: Option<&str>,
        keep: &[String],
    ) -> Result<Begun, Error> {
        self.founding(me)?;
        if did == me {
            return Err(refused(
                "SameAccount",
                "sign in with your own account, not the one becoming the group",
            ));
        }
        let copying = self.copying(&did)?;
        let started = self.store.pending_import(&did);
        let here = self.store.account(&did).map_err(internal)?;
        match started.map_err(internal)? {
            Some(p) if p.founder != me => {
                return Err(refused(
                    "AlreadyHere",
                    "someone else is moving this account here",
                ));
            }
            Some(_) => self.forget(&did),
            None if here.is_some() => {
                return Err(refused("AlreadyHere", "this host has that account already"));
            }
            None => {}
        }
        let mut plan = self.plan_import(&did, address).await?;
        if let Some(e) = plan.refused.take() {
            return Err(e);
        }
        let keep = self.keys_kept(&did, keep).await?;
        let account = take_in(self, &did, &plan.handle, &plan.address, None)?;
        let started = self.store.start_import(&did, me, &keep, now_millis());
        started.map_err(internal)?;
        let off = self.store.deactivate(&did, now_millis(), me, &[], &[]);
        off.map_err(internal)?;
        Ok(Begun {
            copying,
            plan,
            account,
            keep,
        })
    }

    /// Copies the account of a move `begun`: what importAccount answers.
    /// Failing, what it copied is the caller's to discard (`forget`).
    pub(crate) async fn copy_begun(&self, begun: &Begun) -> Result<Value, Error> {
        let (did, plan) = (begun.copying.did.as_str(), &begun.plan);
        let (records, blobs, profile) = self.copy(&begun.copying, plan).await?;
        let named = profile["displayName"].as_str().map(str::trim);
        let display_name = named.filter(|n| !n.is_empty()).unwrap_or(&plan.label);
        // As long as a group's name may be, as its description is cut.
        let display_name: String = display_name.chars().take(NAME_MAX).collect();
        let description = profile["description"].as_str();
        let description: Option<String> =
            description.map(|d| d.chars().take(DESCRIPTION_MAX).collect());
        let named = self
            .store
            .name_import(did, &display_name, description.as_deref());
        named.map_err(internal)?;
        tracing::info!(did, records, blobs, "an account copied here, switched off");
        Ok(json!({
            "did": did,
            "handle": plan.handle,
            "address": plan.address,
            "displayName": display_name,
            "records": records,
            "blobs": blobs,
            "recommendedCreds": creds(self, &begun.account, &begun.keep),
        }))
    }
}

/// Whether `signed` gives `account` to this host, as importAccount said
/// it should: this host its server and a key to its DID, the rotation
/// keys it keeps (`keep`), the keys made for it here, and its handle.
fn gives_here(host: &Host, account: &Account, keep: &[String], signed: &Signed) -> bool {
    let Signed::Update { op, .. } = signed else {
        return false;
    };
    let pds = op.services.get("atproto_pds").map(|s| s.endpoint.as_str());
    let methods = &op.verification_methods;
    let key = |name: &str| methods.get(name).map(String::as_str);
    pds == Some(host.config.public_url.as_str())
        && key("atproto") == Some(&account.signing.public().did_key())
        && key("atproto_kem") == Some(&account.kem.public().did_key())
        && op
            .rotation_keys
            .contains(&host.secrets.rotation.public().did_key())
        && keep.iter().all(|k| op.rotation_keys.contains(k))
        && op
            .also_known_as
            .contains(&format!("at://{}", account.handle))
}

/// Finishes moving an account here: the operation its old server signed
/// sent to the directory, the account switched on, and its group made,
/// run by whoever moved it.
pub async fn complete_import(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<complete_import::Input>,
) -> Result<complete_import::Output, Error> {
    let did = input.did.as_str();
    let done = host.complete_import_as(&me, did, &input.operation);
    let done = done.await?;
    Ok(typed(done)?)
}

impl Host {
    /// Finishes `me`'s move of `did` with `operation`, its old server's
    /// signature: what completeImport answers.
    pub(crate) async fn complete_import_as(
        &self,
        me: &str,
        did: &str,
        operation: &Value,
    ) -> Result<Value, Error> {
        let pending = self.store.pending_import(did).map_err(internal)?;
        let Some(pending) = pending.filter(|p| p.waits_for(me)) else {
            return Err(refused("NotFound", "no move of that account here of yours"));
        };
        let account = self.store.account(did).map_err(internal)?;
        let account = account.expect("a move's account");
        let signed = Signed::from_json(operation).ok();
        let gives = |s: &Signed| gives_here(self, &account, &pending.keep_keys, s);
        let Some(signed) = signed.filter(gives) else {
            return Err(refused(
                "InvalidOperation",
                "the signed operation does not give the account to this host",
            ));
        };
        // The directory may have it already: sent by the account's server, or
        // by a try of this that failed after sending it. It is not sent again.
        let last = self.plc.last_op(did).await.ok().map(|op| op.cid());
        let sent = match last == Some(signed.cid()) {
            true => Ok(()),
            false => self.plc.publish(did, &signed).await,
        };
        sent.map_err(|e| {
            refused(
                "InvalidOperation",
                format!("the directory refused it: {e:#}"),
            )
        })?;
        let on = self.activate_arrived(did, &account.handle);
        on.map_err(internal)?;
        self.tell_spaces(did).await?;
        let group = NewGroup {
            handle: account.handle.clone(),
            founder: me.to_string(),
            display_name: pending.display_name,
            description: pending.description,
            ..NewGroup::default()
        };
        let made = self.make_group(did, &group).await?;
        self.open_spaces(did).await?;
        self.store.end_import(did).map_err(internal)?;
        let logged = self.record(did, me, None, "moved the account here as a group");
        logged.map_err(internal)?;
        let address = self.store.address(did).map_err(internal)?;
        Ok(json!({
            "did": did,
            "handle": account.handle,
            "address": address,
            "meta": made.meta,
            "members": made.members,
        }))
    }
}
