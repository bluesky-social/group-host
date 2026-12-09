//! Who this host starts groups for, while `INVITE_REQUIRED` is on: its
//! founders, each admitted by an invite code an operator made
//! (`org.atgrp.internal.redeemInviteCode`), by an operator
//! (`addFounder`), or by an app the host trusts vouching for them
//! (`redeemAdmission`), and its operators, always. A code admits as many
//! people as its uses, each once; removing a founder leaves their groups
//! as they are, and disabling a code the founders it admitted.

use crate::Host;
use crate::admin::Operator;
use crate::api::invalid;
use crate::group_api::{Member, for_host};
use crate::schema::org::atgrp::internal::{
    add_founder, create_invite_code, disable_invite_code, list_founders, list_invite_codes,
    redeem_admission, redeem_invite_code, remove_founder,
};
use crate::store::Store;
use crate::time::now_millis;
use crate::xrpc::internal;
use anyhow::Result;
use atproto::format::Datetime;
use atproto::lex::kept;
use atproto::{jose, service_auth};
use atproto_client::service_auth::verify_with;
use atproto_server::Error;
use atproto_server::lexicon::Params;
use atproto_server::methods::Sent;
use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use rusqlite::{OptionalExtension, params};
use std::sync::Arc;

/// Someone the host starts groups for, as it admitted them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Founder {
    /// Their place in the list, newest highest.
    pub id: i64,
    pub did: String,
    pub admitted_at: i64,
    /// The operator who added them, if one did.
    pub admitted_by: Option<String>,
    /// The code that admitted them, if one did.
    pub invite_code: Option<String>,
}

/// An invite code, and who used it, first first, with when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteCode {
    /// Its place in the list, newest highest.
    pub id: i64,
    pub code: String,
    pub use_count: i64,
    pub disabled: bool,
    pub created_by: String,
    pub created_at: i64,
    pub uses: Vec<(String, i64)>,
}

fn founder(row: &rusqlite::Row) -> rusqlite::Result<Founder> {
    Ok(Founder {
        id: row.get(0)?,
        did: row.get(1)?,
        admitted_at: row.get(2)?,
        admitted_by: row.get(3)?,
        invite_code: row.get(4)?,
    })
}

fn invite_code(row: &rusqlite::Row) -> rusqlite::Result<InviteCode> {
    Ok(InviteCode {
        id: row.get(0)?,
        code: row.get(1)?,
        use_count: row.get(2)?,
        disabled: row.get(3)?,
        created_by: row.get(4)?,
        created_at: row.get(5)?,
        uses: Vec::new(),
    })
}

impl Store {
    /// Whether `did` is one of the founders admitted.
    pub fn is_founder(&self, did: &str) -> Result<bool> {
        let found =
            self.conn()
                .query_row("SELECT 1 FROM founder WHERE did = ?1", [did], |_| Ok(()));
        Ok(found.optional()?.is_some())
    }

    /// Makes `did` a founder, added by the operator or vouched for by the
    /// app `by`; one already stays as they were admitted.
    pub fn add_founder(&self, did: &str, by: &str, now: i64) -> Result<()> {
        let sql = "INSERT INTO founder (did, admitted_at, admitted_by) VALUES (?1, ?2, ?3)
                   ON CONFLICT (did) DO NOTHING";
        self.conn().execute(sql, params![did, now, by])?;
        Ok(())
    }

    /// Makes `did` no founder; the codes they used stay used.
    pub fn remove_founder(&self, did: &str) -> Result<()> {
        self.conn()
            .execute("DELETE FROM founder WHERE did = ?1", [did])?;
        Ok(())
    }

    /// At most `limit` founders admitted before the one at `before`,
    /// newest first.
    pub fn founders(&self, before: i64, limit: usize) -> Result<Vec<Founder>> {
        let conn = self.conn();
        let sql = "SELECT id, did, admitted_at, admitted_by, invite_code FROM founder
                   WHERE id < ?1 ORDER BY id DESC LIMIT ?2";
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![before, limit as i64], founder)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keeps a new code, made by the operator `by`, admitting `use_count`
    /// people.
    pub fn create_invite_code(&self, code: &str, use_count: i64, by: &str, now: i64) -> Result<()> {
        let sql = "INSERT INTO invite_code (code, use_count, created_by, created_at)
                   VALUES (?1, ?2, ?3, ?4)";
        self.conn()
            .execute(sql, params![code, use_count, by, now])?;
        Ok(())
    }

    /// Stops `code` admitting anyone more: `false` if there is no such
    /// code.
    pub fn disable_invite_code(&self, code: &str) -> Result<bool> {
        let sql = "UPDATE invite_code SET disabled = 1 WHERE code = ?1";
        Ok(self.conn().execute(sql, [code])? > 0)
    }

    /// At most `limit` codes made before the one at `before`, newest
    /// first, each with its uses.
    pub fn invite_codes(&self, before: i64, limit: usize) -> Result<Vec<InviteCode>> {
        let conn = self.conn();
        let sql = "SELECT id, code, use_count, disabled, created_by, created_at FROM invite_code
                   WHERE id < ?1 ORDER BY id DESC LIMIT ?2";
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![before, limit as i64], invite_code)?;
        let mut codes: Vec<InviteCode> = rows.collect::<rusqlite::Result<_>>()?;
        let sql = "SELECT used_by, used_at FROM invite_code_use WHERE code = ?1
                   ORDER BY used_at, rowid";
        let mut uses = conn.prepare(sql)?;
        for code in &mut codes {
            let used = uses.query_map([&code.code], |r| Ok((r.get(0)?, r.get(1)?)))?;
            code.uses = used.collect::<rusqlite::Result<_>>()?;
        }
        Ok(codes)
    }

    /// Admits `did` by `code`, spending one of its uses, in one
    /// transaction: `true` once they are a founder, as one already is,
    /// spending nothing; `false`, spending nothing, when there is no such
    /// code, or it is disabled, has no uses left, or `did` used it before.
    pub fn redeem_invite_code(&self, code: &str, did: &str, now: i64) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let already = tx.query_row("SELECT 1 FROM founder WHERE did = ?1", [did], |_| Ok(()));
        if already.optional()?.is_some() {
            return Ok(true);
        }
        let open = tx.query_row(
            "SELECT c.use_count > (SELECT COUNT(*) FROM invite_code_use u WHERE u.code = c.code)
             FROM invite_code c WHERE c.code = ?1 AND NOT c.disabled",
            [code],
            |r| r.get::<_, bool>(0),
        );
        if open.optional()? != Some(true) {
            return Ok(false);
        }
        let used = tx.execute(
            "INSERT INTO invite_code_use (code, used_by, used_at) VALUES (?1, ?2, ?3)
             ON CONFLICT DO NOTHING",
            params![code, did, now],
        );
        if used? == 0 {
            return Ok(false);
        }
        let admitted = tx.execute(
            "INSERT INTO founder (did, admitted_at, invite_code) VALUES (?1, ?2, ?3)",
            params![did, now, code],
        );
        admitted?;
        tx.commit()?;
        Ok(true)
    }
}

/// A code as someone typed it: without the spaces around it, in lower
/// case, as the host makes them.
fn as_made(code: &str) -> String {
    code.trim().to_lowercase()
}

fn invalid_code(message: &str) -> Error {
    Error::new(StatusCode::BAD_REQUEST, "InvalidInviteCode", message)
}

/// The alphabet of a code: base32's, in lower case.
const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// A new code for the host at `public_url`: its domain with dashes for
/// dots, then two runs of five random letters and digits, 50 bits:
/// `groups-grain-social-k3j9x-a8q2m`.
pub fn new_code(public_url: &str) -> String {
    let url = reqwest::Url::parse(public_url).expect("PUBLIC_URL is an origin");
    let domain = url.host_str().unwrap_or_default().replace('.', "-");
    let mut bytes = [0u8; 10];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut bytes);
    let chars: String = bytes
        .iter()
        .map(|b| ALPHABET[(b % 32) as usize] as char)
        .collect();
    format!("{domain}-{}-{}", &chars[..5], &chars[5..])
}

/// Where a page of a list begins: after the cursor the last page gave, or
/// at the newest.
fn before(cursor: Option<&str>) -> Result<i64, Error> {
    match cursor {
        None => Ok(i64::MAX),
        Some(c) => c.parse().map_err(|_| invalid("a cursor this host gave")),
    }
}

/// `rows`, read one past a page of `limit`: the page, and the cursor to
/// the next when there is one.
fn page_of<T>(mut rows: Vec<T>, limit: usize, id: impl Fn(&T) -> i64) -> (Vec<T>, Option<String>) {
    let more = rows.len() > limit;
    rows.truncate(limit);
    let cursor = rows.last().filter(|_| more).map(|r| id(r).to_string());
    (rows, cursor)
}

/// Makes the caller a founder by an invite code, spending one of its uses:
/// nothing is spent for a caller the host starts groups for already.
pub async fn redeem_invite_code(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<redeem_invite_code::Input>,
) -> Result<redeem_invite_code::Output, Error> {
    if host.founds_anyway(&me) {
        return Ok(redeem_invite_code::Output::new());
    }
    let redeemed = host
        .store
        .redeem_invite_code(&as_made(&input.code), &me, now_millis());
    if !redeemed.map_err(internal)? {
        return Err(invalid_code(
            "no such invite code, or it is disabled or used up, or you used it before",
        ));
    }
    tracing::info!(did = me, "founder admitted by an invite code");
    Ok(redeem_invite_code::Output::new())
}

/// The method an admission is for, as its `lxm` names it.
const ADMISSION: &str = "org.atgrp.internal.redeemAdmission";

fn invalid_admission(why: impl std::fmt::Display) -> Error {
    let message = format!("not an admission this host takes: {why}");
    Error::new(StatusCode::BAD_REQUEST, "InvalidAdmission", message)
}

/// Who vouched in `token`, an admission, and whom for: once it is from an
/// app in `FOUNDER_ISSUERS`, signed with that app's key, for this host
/// and [`ADMISSION`], unlapsed, and naming someone (`sub`). The issuer is
/// judged before its key is read, so a token from anyone else costs no
/// lookup.
async fn admission(host: &Host, token: &str) -> Result<(String, String), Error> {
    let (_, claims) = service_auth::parts(token).map_err(invalid_admission)?;
    let issuer = claims.account();
    if !host.config.founder_issuers.iter().any(|i| i == issuer) {
        return Err(invalid_admission(format!("{issuer} admits no one here")));
    }
    let now = (now_millis() / 1000) as u64;
    let ours = |aud: &str| for_host(host, aud);
    let checked = verify_with(&host.identity, token, ours, ADMISSION, now).await;
    checked.map_err(invalid_admission)?;
    // Service auth's claims are all but `sub`, read from the payload,
    // which `parts` has read already.
    let payload = token.split('.').nth(1).and_then(jose::json_of);
    let sub = payload.and_then(|p| p["sub"].as_str().map(String::from));
    let sub = sub.ok_or_else(|| invalid_admission("it names no one"))?;
    Ok((issuer.to_string(), sub))
}

/// Makes the caller a founder on an app's word: an admission it signed
/// for them. Nothing changes for a caller the host starts groups for
/// already; either way, it answers who vouched.
pub async fn redeem_admission(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<redeem_admission::Input>,
) -> Result<redeem_admission::Output, Error> {
    let (issuer, sub) = admission(&host, &input.token).await?;
    if sub != me {
        return Err(Error::new(
            StatusCode::BAD_REQUEST,
            "AdmissionForAnother",
            format!("this admission is for {sub}, not {me}"),
        ));
    }
    if !host.may_found(&me)? {
        let added = host.store.add_founder(&me, &issuer, now_millis());
        added.map_err(internal)?;
        tracing::info!(did = me, issuer, "founder admitted by an app");
    }
    Ok(redeem_admission::Output::new(kept(&issuer)?))
}

/// Makes an invite code admitting `useCount` people.
pub async fn create_invite_code(
    State(host): State<Arc<Host>>,
    Extension(Operator(me)): Extension<Operator>,
    Sent(input): Sent<create_invite_code::Input>,
) -> Result<create_invite_code::Output, Error> {
    let uses = input.use_count;
    let code = new_code(&host.config.public_url);
    let made = host
        .store
        .create_invite_code(&code, uses, &me, now_millis());
    made.map_err(internal)?;
    tracing::info!(did = me, uses, "invite code made");
    Ok(create_invite_code::Output::new(code))
}

/// Stops an invite code admitting anyone more.
pub async fn disable_invite_code(
    State(host): State<Arc<Host>>,
    Extension(Operator(me)): Extension<Operator>,
    Sent(input): Sent<disable_invite_code::Input>,
) -> Result<disable_invite_code::Output, Error> {
    let disabled = host.store.disable_invite_code(&as_made(&input.code));
    if !disabled.map_err(internal)? {
        return Err(invalid_code("no such invite code"));
    }
    tracing::info!(did = me, "invite code disabled");
    Ok(disable_invite_code::Output::new())
}

/// The invite codes made, newest first, with who used each.
pub async fn list_invite_codes(
    State(host): State<Arc<Host>>,
    Extension(_): Extension<Operator>,
    Params(p): Params<list_invite_codes::Params>,
) -> Result<list_invite_codes::Output, Error> {
    let limit = usize::try_from(p.limit).expect("the lexicon bounds it");
    let rows = host
        .store
        .invite_codes(before(p.cursor.as_deref())?, limit + 1);
    let (codes, cursor) = page_of(rows.map_err(internal)?, limit, |c| c.id);
    let mut listed = Vec::new();
    for c in codes {
        let mut uses = Vec::new();
        for (by, at) in &c.uses {
            uses.push(list_invite_codes::Use::new(
                kept(by)?,
                Datetime::from_millis(*at),
            ));
        }
        listed.push(list_invite_codes::InviteCode::new(
            c.code,
            c.use_count,
            c.disabled,
            kept(&c.created_by)?,
            Datetime::from_millis(c.created_at),
            uses,
        ));
    }
    let mut out = list_invite_codes::Output::new(listed);
    out.cursor = cursor;
    Ok(out)
}

/// Makes someone a founder, with no code.
pub async fn add_founder(
    State(host): State<Arc<Host>>,
    Extension(Operator(me)): Extension<Operator>,
    Sent(input): Sent<add_founder::Input>,
) -> Result<add_founder::Output, Error> {
    let did = input.did.as_str();
    let added = host.store.add_founder(did, &me, now_millis());
    added.map_err(internal)?;
    tracing::info!(did = me, founder = did, "founder added");
    Ok(add_founder::Output::new())
}

/// Stops starting groups for someone; their groups stay.
pub async fn remove_founder(
    State(host): State<Arc<Host>>,
    Extension(Operator(me)): Extension<Operator>,
    Sent(input): Sent<remove_founder::Input>,
) -> Result<remove_founder::Output, Error> {
    let did = input.did.as_str();
    host.store.remove_founder(did).map_err(internal)?;
    tracing::info!(did = me, founder = did, "founder removed");
    Ok(remove_founder::Output::new())
}

/// The founders admitted, newest first, and how.
pub async fn list_founders(
    State(host): State<Arc<Host>>,
    Extension(_): Extension<Operator>,
    Params(p): Params<list_founders::Params>,
) -> Result<list_founders::Output, Error> {
    let limit = usize::try_from(p.limit).expect("the lexicon bounds it");
    let rows = host.store.founders(before(p.cursor.as_deref())?, limit + 1);
    let (founders, cursor) = page_of(rows.map_err(internal)?, limit, |f| f.id);
    let views = host
        .actor_views(founders.iter().map(|f| f.did.as_str()))
        .await;
    let mut listed = Vec::new();
    for f in founders {
        let actor = &views[&f.did];
        let at = Datetime::from_millis(f.admitted_at);
        let mut founder = list_founders::Founder::new(actor.did.clone(), at);
        founder.handle = actor.handle.clone();
        founder.admitted_by = f.admitted_by.as_deref().map(kept).transpose()?;
        founder.invite_code = f.invite_code;
        listed.push(founder);
    }
    let mut out = list_founders::Output::new(listed);
    out.cursor = cursor;
    Ok(out)
}
