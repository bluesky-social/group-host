//! Moderation, a group's own: reports in, labels out, a queue between.
//!
//! - **Labels** are `com.atproto.label.record` records the group writes,
//!   as any record of its own, beside their subject: a record's in the
//!   space it is in, an account's, or a member's public record's, in the
//!   members space by custom. Whoever reads the content reads its labels.
//!   Deleting a label takes it back; the queue keeps that it was written,
//!   and by whom.
//! - **The queue** (subjects, their status and tags, what happened to
//!   each) is the host's to keep, not the group's to publish.
//! - **Reports** come through `org.atgrp.mod.submitReport`, from whoever
//!   can read what they report: an account in the group, a record in one
//!   of its spaces here, or a member's record in their public repo.
//! - **Appeals** come through `org.atgrp.mod.submitAppeal`, from the
//!   account a label or an ejection is on, or the author of the record
//!   labelled, though they have left; `org.atgrp.mod.querySelfHistory`
//!   shows them what the group did, and nothing of who did it.

use crate::Host;
use crate::api::{invalid, invalid_cursor};
use crate::authority::Access;
use crate::group::members_space;
use crate::group_api::{Doer, Member, group_of};
use crate::index_api::served;
use crate::rbac::{LABEL, NS};
use crate::repo::Write;
use crate::schema::com::atproto::label::defs::{LabelValueDefinition, LabelValueDefinitionStrings};
use crate::schema::org::atgrp::internal::defs::{ActorView, ModRecordView};
use crate::schema::org::atgrp::internal::{
    delete_label_definition, get_mod_subject_blob, put_label_definition,
};
use crate::schema::org::atgrp::mod_::defs::{
    AppealEvent, EjectEvent, EventView, EventViewEvent, LabelEvent, ReportEvent, StatusEvent,
    SubjectView, TagEvent,
};
use crate::schema::org::atgrp::mod_::{
    query_self_history, query_subject_history, query_subjects, submit_appeal, submit_report,
    update_subject,
};
use crate::store::Store;
use crate::takedown::Reviewed;
use crate::time::now_millis;
use crate::xrpc::internal;
use anyhow::Result;
use atproto::blob;
use atproto::format::{Datetime, Did};
use atproto::lex::{self, kept};
use atproto::space::{SPACE_URI_PREFIX, SpaceRecordUri};
use atproto::{AtUri, Cid, drisl, syntax};
use atproto_server::Error;
use atproto_server::lexicon::Params;
use atproto_server::methods::{Reply, Sent};
use axum::Extension;
use axum::extract::State;
use axum::http::StatusCode;
use rusqlite::{OptionalExtension, Row, params};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// A subject in a group's queue: an account's DID, or a record's URI.
#[derive(Debug, Clone, PartialEq)]
pub struct Subject {
    pub subject: String,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub reports: i64,
    /// Its moderators' tags, in order.
    pub tags: Vec<String>,
}

/// Something that happened to a subject: a `report`, an `appeal`, a
/// `status` set, `tag`s added or taken away, a `label` written or taken
/// back (`negate`), or an `eject`ion.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Event {
    /// Its place in the host's history, once kept.
    pub seq: i64,
    pub kind: String,
    pub actor: Option<String>,
    /// The version of a record subject it is about.
    pub cid: Option<String>,
    pub reason_type: Option<String>,
    pub reason: Option<String>,
    /// The rule a report cites.
    pub rule: Option<String>,
    /// The status a moderator set.
    pub status: Option<String>,
    pub val: Option<String>,
    /// The label record written.
    pub uri: Option<String>,
    pub note: Option<String>,
    /// The tags a moderator added, and those taken away.
    pub add: Vec<String>,
    pub remove: Vec<String>,
    pub created_at: i64,
}

const SUBJECT_COLUMNS: &str = "s.subject, s.status, s.created_at, s.updated_at,
    (SELECT count(*) FROM mod_event e WHERE e.grp = s.grp AND e.subject = s.subject AND e.kind = 'report'),
    (SELECT group_concat(t.tag, ',' ORDER BY t.tag) FROM mod_tag t WHERE t.grp = s.grp AND t.subject = s.subject)";

const EVENT_COLUMNS: &str = "seq, kind, actor, cid, reason_type, reason, rule, status, val, uri, note, created_at, added, removed, subject";

/// Tags as a column keeps them: joined by commas, which a tag never holds.
fn joined(tags: &[String]) -> Option<String> {
    (!tags.is_empty()).then(|| tags.join(","))
}

/// Tags as a column kept them.
fn split(tags: Option<String>) -> Vec<String> {
    tags.map(|t| t.split(',').map(String::from).collect())
        .unwrap_or_default()
}

fn subject_row(row: &Row) -> rusqlite::Result<Subject> {
    Ok(Subject {
        subject: row.get(0)?,
        status: row.get(1)?,
        created_at: row.get(2)?,
        updated_at: row.get(3)?,
        reports: row.get(4)?,
        tags: split(row.get(5)?),
    })
}

/// An event, and the subject it happened to.
fn event_row(row: &Row) -> rusqlite::Result<(String, Event)> {
    let event = Event {
        seq: row.get(0)?,
        kind: row.get(1)?,
        actor: row.get(2)?,
        cid: row.get(3)?,
        reason_type: row.get(4)?,
        reason: row.get(5)?,
        rule: row.get(6)?,
        status: row.get(7)?,
        val: row.get(8)?,
        uri: row.get(9)?,
        note: row.get(10)?,
        created_at: row.get(11)?,
        add: split(row.get(12)?),
        remove: split(row.get(13)?),
    };
    Ok((row.get(14)?, event))
}

/// A history's order, the newest first or the oldest, as SQL compares
/// and sorts by `seq`; and where a page after the event `after` starts.
fn order(newest: bool, after: Option<i64>) -> (&'static str, &'static str, i64) {
    match newest {
        true => ("<", "DESC", after.unwrap_or(i64::MAX)),
        false => (">", "ASC", after.unwrap_or(0)),
    }
}

impl Store {
    /// Keeps `event` on `subject` in `group`'s queue, opening the subject
    /// if it is new. A status set is the subject's, and tags its to have
    /// or lose; a report or an appeal reopens one resolved, as someone
    /// asks again.
    pub fn moderate(&self, group: &str, subject: &str, event: &Event) -> Result<i64> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let e = event;
        let reopen = matches!(e.kind.as_str(), "report" | "appeal");
        tx.execute(
            "INSERT INTO mod_subject (grp, subject, status, created_at, updated_at) VALUES (?1, ?2, 'open', ?3, ?3)
             ON CONFLICT (grp, subject) DO UPDATE SET updated_at = ?3,
             status = coalesce(?5, CASE WHEN ?4 AND status = 'resolved' THEN 'open' ELSE status END)",
            params![group, subject, e.created_at, reopen, e.status],
        )?;
        for tag in &e.add {
            tx.execute(
                "INSERT INTO mod_tag (grp, subject, tag) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
                params![group, subject, tag],
            )?;
        }
        for tag in &e.remove {
            tx.execute(
                "DELETE FROM mod_tag WHERE grp = ?1 AND subject = ?2 AND tag = ?3",
                params![group, subject, tag],
            )?;
        }
        tx.execute(
            "INSERT INTO mod_event (grp, subject, kind, actor, cid, reason_type, reason, rule, status, val, uri, note, added, removed, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                group,
                subject,
                e.kind,
                e.actor,
                e.cid,
                e.reason_type,
                e.reason,
                e.rule,
                e.status,
                e.val,
                e.uri,
                e.note,
                joined(&e.add),
                joined(&e.remove),
                e.created_at
            ],
        )?;
        let seq = tx.last_insert_rowid();
        tx.commit()?;
        Ok(seq)
    }

    /// `subject` in `group`'s queue.
    pub fn subject(&self, group: &str, subject: &str) -> Result<Option<Subject>> {
        let conn = self.conn();
        let sql = format!(
            "SELECT {SUBJECT_COLUMNS} FROM mod_subject s WHERE s.grp = ?1 AND s.subject = ?2"
        );
        Ok(conn
            .query_row(&sql, params![group, subject], subject_row)
            .optional()?)
    }

    /// `group`'s queue, of `status` if named, with any of `tags` if any
    /// are named, in the order `sort` names: `oldest` or `newest` made,
    /// or the latest `updated` first; after `after` (the time it sorts by,
    /// and a subject), at most `limit`.
    pub fn subjects(
        &self,
        group: &str,
        status: Option<&str>,
        tags: &[String],
        sort: &str,
        after: Option<(i64, &str)>,
        limit: u32,
    ) -> Result<Vec<Subject>> {
        let (column, op, order, start) = match sort {
            "newest" => ("created_at", "<", "DESC", i64::MAX),
            "updated" => ("updated_at", "<", "DESC", i64::MAX),
            _ => ("created_at", ">", "ASC", i64::MIN),
        };
        let (at, past) = after.unwrap_or((start, ""));
        let tags = (!tags.is_empty()).then(|| json!(tags).to_string());
        let conn = self.conn();
        let sql = format!(
            "SELECT {SUBJECT_COLUMNS} FROM mod_subject s WHERE s.grp = ?1
             AND (?2 IS NULL OR s.status = ?2)
             AND (?3 IS NULL OR EXISTS (SELECT 1 FROM mod_tag t WHERE t.grp = s.grp
                 AND t.subject = s.subject AND t.tag IN (SELECT value FROM json_each(?3))))
             AND (s.{column} {op} ?4 OR (s.{column} = ?4 AND s.subject > ?5))
             ORDER BY s.{column} {order}, s.subject LIMIT ?6"
        );
        let mut q = conn.prepare(&sql)?;
        let rows = q.query_map(params![group, status, tags, at, past, limit], subject_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What happened to `subject` in `group`'s queue, the `newest` first
    /// or the oldest: of the version `cid` alone if named, after the
    /// event `after`, at most `limit`.
    pub fn events(
        &self,
        group: &str,
        subject: &str,
        cid: Option<&str>,
        newest: bool,
        after: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Event>> {
        let (op, order, after) = order(newest, after);
        let conn = self.conn();
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM mod_event WHERE grp = ?1 AND subject = ?2
             AND (?3 IS NULL OR cid = ?3) AND seq {op} ?4 ORDER BY seq {order} LIMIT ?5"
        );
        let mut q = conn.prepare(&sql)?;
        let rows = q.query_map(params![group, subject, cid, after, limit], event_row)?;
        let rows = rows.map(|r| r.map(|(_, e)| e));
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The subjects in `group`'s queue that are `account`, or a record of
    /// theirs: in a public repo, or in one of the group's spaces.
    pub fn subjects_of(&self, group: &str, account: &str) -> Result<Vec<String>> {
        let conn = self.conn();
        let public = format!("at://{account}/");
        let spaces = format!("{SPACE_URI_PREFIX}{group}/");
        let sql = "SELECT subject FROM mod_subject WHERE grp = ?1 AND (subject = ?2
             OR substr(subject, 1, length(?3)) = ?3 OR substr(subject, 1, length(?4)) = ?4)
             ORDER BY subject";
        let mut q = conn.prepare(sql)?;
        let rows = q.query_map(params![group, account, public, spaces], |r| r.get(0))?;
        let subjects: Vec<String> = rows.collect::<rusqlite::Result<_>>()?;
        // A record in a space is its author's by the repo its URI names.
        let theirs = subjects.into_iter().filter(|s| account_of(s) == account);
        Ok(theirs.collect())
    }

    /// What happened to `subjects` in `group`'s queue that its subject
    /// sees: neither reports nor tags. The `newest` first or the oldest,
    /// after the event `after`, at most `limit`; each with its subject.
    pub fn own_events(
        &self,
        group: &str,
        subjects: &[String],
        newest: bool,
        after: Option<i64>,
        limit: u32,
    ) -> Result<Vec<(String, Event)>> {
        let (op, order, after) = order(newest, after);
        let conn = self.conn();
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM mod_event WHERE grp = ?1
             AND subject IN (SELECT value FROM json_each(?2)) AND kind NOT IN ('report', 'tag')
             AND seq {op} ?3 ORDER BY seq {order} LIMIT ?4"
        );
        let mut q = conn.prepare(&sql)?;
        let subjects = json!(subjects).to_string();
        let rows = q.query_map(params![group, subjects, after, limit], event_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether `subject` in `group`'s queue bears what its subject may
    /// appeal: a label written and not since taken back, or an ejection.
    pub fn appealable(&self, group: &str, subject: &str) -> Result<bool> {
        let conn = self.conn();
        let sql = "SELECT EXISTS (SELECT 1 FROM mod_event e WHERE e.grp = ?1 AND e.subject = ?2
             AND (e.kind = 'eject' OR (e.kind = 'label' AND NOT EXISTS (SELECT 1 FROM mod_event n
                 WHERE n.grp = e.grp AND n.subject = e.subject AND n.kind = 'negate'
                 AND n.uri = e.uri AND n.seq > e.seq))))";
        Ok(conn.query_row(sql, params![group, subject], |r| r.get(0))?)
    }
}

fn forbidden(message: impl Into<String>) -> Error {
    Error::new(StatusCode::FORBIDDEN, "Forbidden", message)
}

fn not_found() -> Error {
    Error::new(
        StatusCode::BAD_REQUEST,
        "SubjectNotFound",
        "the subject has never been reported",
    )
}

fn invalid_subject(message: &str) -> Error {
    Error::new(StatusCode::BAD_REQUEST, "InvalidSubject", message)
}

/// The space a record's URI is in, `at:space/<authority>/<type>/<skey>`,
/// and its authority, for a URI of a record inside one, each of its parts
/// what it says: so a URI anyone sends is bounded, as its parts are.
pub fn space_of(uri: &str) -> Option<(String, String)> {
    let record = SpaceRecordUri::parse(uri).ok()?;
    Some((record.space.to_string(), record.space.authority))
}

/// The account a public record's URI is in, `at://<did>/<collection>/<rkey>`,
/// a record in no space, each of its parts what it says.
fn public_of(uri: &str) -> Option<String> {
    let at = AtUri::parse(uri).ok()?;
    let record = at.rkey().is_some() && at.fragment().is_none();
    let did = Some(at.authority()).filter(|did| record && syntax::is_did(did));
    did.map(String::from)
}

/// Refuses a record subject's URI that is neither in one of `group`'s
/// spaces nor in a public repo.
fn record_in(group: &str, uri: &str) -> Result<(), Error> {
    let ours = space_of(uri).is_some_and(|(_, authority)| authority == group);
    if !ours && public_of(uri).is_none() {
        return Err(invalid_subject(
            "not a record in one of this group's spaces, nor in a public repo",
        ));
    }
    Ok(())
}

/// Refuses a subject that is neither an account's DID nor a record's URI
/// in one of `group`'s spaces or in a public repo.
fn subject_of(group: &str, subject: &str) -> Result<(), Error> {
    match syntax::is_did(subject) {
        true => Ok(()),
        false => record_in(group, subject),
    }
}

/// A subject as the queue keys it, from the `subject` a caller sends, and
/// the version of a record it names in `cid`: an account has none.
fn subject_in(
    group: &str,
    subject: &atproto::format::Uri,
    cid: Option<&atproto::format::CidString>,
) -> Result<(String, Option<String>), Error> {
    let subject = subject.as_str();
    subject_of(group, subject)?;
    let cid = cid.filter(|_| !syntax::is_did(subject));
    Ok((subject.to_string(), cid.map(|c| c.to_string())))
}

/// Whether `subject` in `group` is `me`'s: my account, or a record I
/// wrote, in my public repo or in one of the group's spaces.
fn owns(group: &str, me: &str, subject: &str) -> bool {
    let in_space = space_of(subject).is_some_and(|(_, authority)| authority == group);
    subject == me
        || public_of(subject).is_some_and(|did| did == me)
        || (in_space && account_of(subject) == me)
}

impl Host {
    /// Refuses a label among `writes` in `group`'s `space` whose subject is
    /// neither an account nor a record in that same space, nor, in the
    /// members space, a member's public record: a label sits beside what
    /// it is about, so exactly those who read the one read the other.
    pub(crate) fn beside(&self, group: &str, space: &str, writes: &[Write]) -> Result<(), Error> {
        let members = space == members_space(group);
        for write in writes {
            let (collection, _) = write.path();
            let Some(value) = write.value().filter(|_| collection == LABEL) else {
                continue;
            };
            let subject = value["uri"].as_str().unwrap_or_default();
            let here = space_of(subject).is_some_and(|(s, _)| s == space);
            if here || syntax::is_did(subject) {
                continue;
            }
            // A public record's author's roles, in the members space alone.
            let roles = match public_of(subject).filter(|_| members) {
                Some(did) => self.roles(group, &did).map_err(internal)?,
                None => Vec::new(),
            };
            if roles.is_empty() {
                return Err(invalid(
                    "a label's uri is an account's DID, a record's in the space it is written in, \
                     or in the members space a member's public record",
                ));
            }
        }
        Ok(())
    }
}

impl Host {
    /// Refuses `me` unless they may do `action` in `group`, a group here.
    fn moderator(&self, me: &str, group: &str, action: &str) -> Result<(), Error> {
        group_of(self, group)?;
        if !self.may_do(group, me, action)? {
            return Err(forbidden(format!("missing {action}")));
        }
        Ok(())
    }

    /// The labels among `writes` that delete one, as they are before the
    /// writes are made in `space`, by key: what a deletion takes back.
    pub(crate) fn labels_going(
        &self,
        group: &str,
        space: &str,
        writes: &[Write],
    ) -> Result<Vec<(String, Value)>, Error> {
        let mut out = Vec::new();
        for write in writes {
            let (collection, rkey) = write.path();
            if collection != LABEL || !matches!(write, Write::Delete { .. }) {
                continue;
            }
            let found = self.group_record(group, space, LABEL, rkey);
            if let Some(label) = found.map_err(internal)? {
                out.push((rkey.to_string(), label));
            }
        }
        Ok(out)
    }

    /// Notes each label among `made` in `group`'s queue, as `member` wrote
    /// it in `space`: a label written, or one taken back by deleting it,
    /// as `going` had it.
    pub(crate) fn labelled(
        &self,
        group: &str,
        space: &str,
        member: &str,
        made: &[Write],
        going: &[(String, Value)],
    ) -> Result<(), Error> {
        // A deletion is of a label there: one where there is none is left
        // out of what is made.
        let labels = made.iter().filter(|w| w.path().0 == LABEL).filter_map(|w| {
            let gone = going.iter().find(|(k, _)| k == w.path().1);
            Some((w, w.value().or(gone.map(|(_, l)| l))?))
        });
        for (write, label) in labels {
            let kind = match write {
                Write::Delete { .. } => "negate",
                _ => "label",
            };
            let rkey = write.path().1;
            let text = |key: &str| label[key].as_str().map(String::from);
            let event = Event {
                kind: kind.into(),
                actor: Some(member.into()),
                cid: text("cid"),
                val: text("val"),
                uri: Some(format!("{space}/{group}/{LABEL}/{rkey}")),
                created_at: now_millis(),
                ..Event::default()
            };
            let subject = text("uri").unwrap_or_default();
            let kept = self.store.moderate(group, &subject, &event);
            kept.map_err(internal)?;
        }
        Ok(())
    }
}

/// The account a subject is, or whose record it is: a record's repo, as
/// the queue keeps it, in a space or a public repo.
fn account_of(key: &str) -> String {
    // One in a space's author comes after the space; a public record's
    // repo first.
    if let Ok(record) = SpaceRecordUri::parse(key) {
        return record.author;
    }
    AtUri::parse(key).map_or_else(|_| key.to_string(), |at| at.authority().to_string())
}

/// A subject as the queue answers it (`mod.defs#subjectView`), with
/// `actors`, the people it names as a view names them.
fn subject_view(s: &Subject, actors: &HashMap<String, ActorView>) -> Result<SubjectView, Error> {
    let at = Datetime::from_millis;
    let (created, updated) = (at(s.created_at), at(s.updated_at));
    let mut view = SubjectView::new(kept(&s.subject)?, s.status.clone(), created, updated);
    view.actor = actors.get(&account_of(&s.subject)).cloned();
    view.report_count = Some(s.reports);
    view.tags = Some(s.tags.clone());
    Ok(view)
}

/// Tags as an event lists them: none, when there are none.
fn tags_of(tags: &[String]) -> Option<Vec<String>> {
    (!tags.is_empty()).then(|| tags.to_vec())
}

/// An event on `subject` as a history answers it (`mod.defs#eventView`):
/// one of the kinds the union holds, with who did it as `actors` names
/// them. A negation is the label taken back. Without `actors`, the event
/// as its subject sees it: without who did it, nor any note.
fn event_view(
    subject: &str,
    e: &Event,
    actors: Option<&HashMap<String, ActorView>>,
) -> Result<EventView, Error> {
    let note = e.note.clone().filter(|_| actors.is_some());
    let event = match e.kind.as_str() {
        "report" => {
            let mut report = ReportEvent::new(e.reason_type.clone().unwrap_or_default());
            report.reason = e.reason.clone();
            report.rule = e.rule.as_deref().map(kept).transpose()?;
            EventViewEvent::ReportEvent(Box::new(report))
        }
        "appeal" => {
            let mut appeal = AppealEvent::new();
            appeal.note = note;
            EventViewEvent::AppealEvent(Box::new(appeal))
        }
        "status" => {
            let mut changed = StatusEvent::new(e.status.clone().unwrap_or_default());
            changed.note = note;
            EventViewEvent::StatusEvent(Box::new(changed))
        }
        "tag" => {
            let mut tagged = TagEvent::new();
            tagged.add = tags_of(&e.add);
            tagged.remove = tags_of(&e.remove);
            EventViewEvent::TagEvent(Box::new(tagged))
        }
        "label" | "negate" => {
            let uri = kept(e.uri.as_deref().unwrap_or_default())?;
            let mut label = LabelEvent::new(uri, e.val.clone().unwrap_or_default());
            label.deleted = Some(e.kind == "negate");
            EventViewEvent::LabelEvent(Box::new(label))
        }
        _ => EventViewEvent::EjectEvent(Box::new(EjectEvent::new())),
    };
    let at = Datetime::from_millis(e.created_at);
    let mut view = EventView::new(e.seq.to_string(), at, kept(subject)?, event);
    view.cid = e.cid.as_deref().map(kept).transpose()?;
    if let Some((did, actors)) = actors.and(e.actor.as_ref()).zip(actors) {
        view.created_by = Some(kept(did)?);
        view.creator = actors.get(did).cloned();
    }
    Ok(view)
}

/// The order `sort` asks for among `known`, the first unless it says.
fn sort_of(asked: &str, known: &[&'static str]) -> Result<&'static str, Error> {
    let found = known.iter().find(|k| **k == asked).copied();
    found.ok_or_else(|| invalid(format!("sort is one of {}", known.join(", "))))
}

/// The event a page of a history starts after, as its cursor names it.
fn after_event(cursor: Option<&str>) -> Result<Option<i64>, Error> {
    let cursor = cursor.map(str::parse::<i64>);
    cursor.transpose().map_err(|_| invalid_cursor())
}

/// A page's size, as the lexicon bounds it (1 to 100).
fn page_of(limit: i64) -> u32 {
    u32::try_from(limit).expect("the lexicon bounds it")
}

/// The group's queue, of a status if asked, with any of the tags asked,
/// in the order asked (the oldest first unless it says), for one holding
/// `mod.read`, or an app signed in as the group with its `rpc:` scope.
pub async fn query_subjects(
    State(host): State<Arc<Host>>,
    Extension(doer): Extension<Doer>,
    Params(p): Params<query_subjects::Params>,
) -> Result<query_subjects::Output, Error> {
    let lxm = query_subjects::NSID;
    let asked = p.group.as_ref().map(Did::as_str);
    let (group, _) = doer.doing(&host, lxm, asked, "mod.read")?;
    let limit = page_of(p.limit);
    let sort = sort_of(&p.sort, &["oldest", "newest", "updated"])?;
    let cursor = p.cursor.as_deref();
    let after = match cursor.map(|c| c.split_once(':').unwrap_or((c, ""))) {
        None => None,
        Some((at, subject)) => {
            let at = at.parse::<i64>().map_err(|_| invalid_cursor())?;
            Some((at, subject))
        }
    };
    let tags = p.tags.as_deref().unwrap_or_default();
    let status = p.status.as_deref();
    let subjects = host
        .store
        .subjects(&group, status, tags, sort, after, limit)
        .map_err(internal)?;
    let accounts: Vec<String> = subjects.iter().map(|s| account_of(&s.subject)).collect();
    let actors = host.actor_views(accounts.iter().map(String::as_str)).await;
    let views = subjects.iter().map(|s| subject_view(s, &actors));
    let mut out = query_subjects::Output::new(views.collect::<Result<_, _>>()?);
    if subjects.len() == limit as usize
        && let Some(last) = subjects.last()
    {
        let at = match sort {
            "updated" => last.updated_at,
            _ => last.created_at,
        };
        out.cursor = Some(format!("{at}:{}", last.subject));
    }
    Ok(out)
}

/// What happened to a subject in the group's queue, the newest first
/// unless asked, a page at a time; and a record subject itself, as a
/// moderator reviews it. For one holding `mod.read`, or an app signed in
/// as the group with its `rpc:` scope, which sees the record as its
/// member would.
pub async fn query_subject_history(
    State(host): State<Arc<Host>>,
    Extension(doer): Extension<Doer>,
    Params(p): Params<query_subject_history::Params>,
) -> Result<query_subject_history::Output, Error> {
    let lxm = query_subject_history::NSID;
    let asked = p.group.as_ref().map(Did::as_str);
    let (group, me) = doer.doing(&host, lxm, asked, "mod.read")?;
    let subject = p.subject.as_str();
    subject_of(&group, subject)?;
    let limit = page_of(p.limit);
    let newest = sort_of(&p.sort, &["newest", "oldest"])? == "newest";
    let after = after_event(p.cursor.as_deref())?;
    let cid = p.cid.as_ref().map(|c| c.as_str());
    let events = host
        .store
        .events(&group, subject, cid, newest, after, limit)
        .map_err(internal)?;
    let actors = host.actor_views(events.iter().filter_map(|e| e.actor.as_deref()));
    let actors = actors.await;
    let views = events.iter().map(|e| event_view(subject, e, Some(&actors)));
    let mut out = query_subject_history::Output::new(views.collect::<Result<_, _>>()?);
    if events.len() == limit as usize
        && let Some(last) = events.last()
    {
        out.cursor = Some(last.seq.to_string());
    }
    let reviewed = host.reviewed(&group, subject, &me).await;
    if let Some(r) = reviewed.map_err(internal)? {
        let (cid, at) = (r.record.cid.into(), r.record.indexed_at);
        let at = Datetime::from_millis(at);
        let view = ModRecordView::new(p.subject, cid, value_of(&r), at, r.taken_down);
        out.record = Some(view);
    }
    Ok(out)
}

/// A reviewed record's value, as JSON.
fn value_of(r: &Reviewed) -> Value {
    let value = drisl::decode(&r.record.value).expect("a record the host indexed");
    value.to_json()
}

/// A file a record subject holds, for a moderator reviewing it, whom its
/// space lets read it: served though the group took the record down.
pub async fn get_mod_subject_blob(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<get_mod_subject_blob::Params>,
) -> Result<Reply<lex::Raw>, Error> {
    let group = p.group.as_str();
    host.moderator(&me, group, "mod.read")?;
    let subject = p.subject.as_str();
    subject_of(group, subject)?;
    let cid = Cid::parse(p.cid.as_str()).map_err(|e| invalid(format!("cid: {e}")))?;
    let gone = || Error::new(StatusCode::BAD_REQUEST, "NotFound", "no such file here");
    let reviewed = host.reviewed(group, subject, &me).await;
    let reviewed = reviewed.map_err(internal)?;
    let holds = |r: &Reviewed| blob::refs(&value_of(r)).iter().any(|b| b.cid == cid);
    let r = reviewed.filter(holds).ok_or_else(gone)?;
    let fetched = host.space_blob(group, &r.space, &r.record.did, &cid).await;
    let (mime, bytes) = fetched.ok_or_else(gone)?;
    Ok(served(mime, bytes))
}

/// The tags asked under `key`, each in label value syntax.
fn tags_in(listed: Option<Vec<String>>, key: &str) -> Result<Vec<String>, Error> {
    let tags = listed.unwrap_or_default();
    if let Some(bad) = tags.iter().find(|t| !is_own_label(t)) {
        return Err(invalid(format!(
            "{key}: {bad} is not lowercase letters and hyphens"
        )));
    }
    Ok(tags)
}

/// Changes a subject: its status (reopening it, or resolving it), a note
/// beside it, its tags, each only if asked. A status or a note is a
/// status event, a status unasked the one it has; tags, a tag event. For
/// one holding `mod.resolve`, or an app signed in as the group with its
/// `rpc:` scope, as its member.
pub async fn update_subject(
    State(host): State<Arc<Host>>,
    Extension(doer): Extension<Doer>,
    Sent(input): Sent<update_subject::Input>,
) -> Result<update_subject::Output, Error> {
    let lxm = update_subject::NSID;
    let asked = input.group.as_ref().map(Did::as_str);
    let (group, me) = doer.doing(&host, lxm, asked, "mod.resolve")?;
    let (subject, cid) = subject_in(&group, &input.subject, input.cid.as_ref())?;
    let add = tags_in(input.add_tags, "addTags")?;
    let remove = tags_in(input.remove_tags, "removeTags")?;
    let found = host.store.subject(&group, &subject);
    let found = found.map_err(internal)?.ok_or_else(not_found)?;
    let now = now_millis();
    let at = Event {
        actor: Some(me),
        cid,
        created_at: now,
        ..Event::default()
    };
    let status = input.status.as_deref();
    let note = input.note;
    let mut events = Vec::new();
    if status.is_some() || note.is_some() {
        events.push(Event {
            kind: "status".into(),
            status: Some(status.unwrap_or(found.status.as_str()).into()),
            note,
            ..at.clone()
        });
    }
    if !add.is_empty() || !remove.is_empty() {
        events.push(Event {
            kind: "tag".into(),
            add,
            remove,
            ..at
        });
    }
    for event in &events {
        let kept = host.store.moderate(&group, &subject, event);
        kept.map_err(internal)?;
    }
    let now = host.store.subject(&group, &subject);
    let now = now.map_err(internal)?;
    let now = now.expect("found above");
    let actors = host.actor_views([account_of(&now.subject).as_str()]).await;
    subject_view(&now, &actors)
}

/// Whether the group's labeler takes reports where it lists `key`: it
/// does unless it lists them, and lists `value` among them.
fn accepts(labeler: &Value, key: &str, value: &str) -> bool {
    labeler[key]
        .as_array()
        .is_none_or(|listed| listed.iter().any(|v| v == value))
}

/// A report, from one who can read its subject: an account in a group
/// here, a record in one of its spaces, or a member's public record, into
/// that group's queue.
pub async fn submit_report(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<submit_report::Input>,
) -> Result<submit_report::Output, Error> {
    let group = input.group.as_str();
    group_of(&host, group)?;
    let reason_type = input.reason_type.as_str();
    // A rule is cited by its URI, a record's in the group's members space.
    let rule = input.rule.as_ref().map(|r| r.as_str());
    let members = members_space(group);
    if rule.is_some_and(|r| space_of(r).is_none_or(|(space, _)| space != members)) {
        return Err(invalid("rule is a rule in the group's members space"));
    }
    let (subject, cid) = subject_in(group, &input.subject, input.cid.as_ref())?;
    let labeler = host.labeler_of(group)?;
    if !accepts(&labeler, "reasonTypes", reason_type) {
        return Err(invalid(format!(
            "the group takes no reports of {reason_type}"
        )));
    }
    // A record in a space is reported in its own; an account, or a
    // member's public record, in the members space, where its labels go.
    let collection = match SpaceRecordUri::parse(&subject) {
        Ok(record) => Some(record.collection),
        Err(_) => AtUri::parse(&subject)
            .ok()
            .and_then(|at| at.collection().map(String::from)),
    };
    let kind = if collection.is_some() {
        "record"
    } else {
        "account"
    };
    let space = match space_of(&subject) {
        Some((space, _)) => space,
        None => {
            let account = public_of(&subject).unwrap_or_else(|| subject.clone());
            let roles = host.roles(group, &account).map_err(internal)?;
            if roles.is_empty() {
                return Err(invalid_subject("not a member of this group"));
            }
            members
        }
    };
    let taken = accepts(&labeler, "subjectTypes", kind)
        && collection.is_none_or(|c| accepts(&labeler, "subjectCollections", &c));
    if !taken {
        return Err(invalid_subject("the group takes no reports of this kind"));
    }
    let hosted = host.store.space(&space).map_err(internal)?;
    let hosted = hosted.ok_or_else(|| invalid_subject("not in a space hosted here"))?;
    let reads = host.may(&space, &hosted, Some(me.as_str()), Access::Read);
    if !reads.map_err(internal)? {
        return Err(invalid_subject("not in a space you can read"));
    }
    // Counted once it goes in the queue: a refused one fills nothing.
    host.spend(&crate::limits::REPORTS, &me, 1)?;
    let now = now_millis();
    let event = Event {
        kind: "report".into(),
        actor: Some(me),
        cid,
        reason_type: Some(reason_type.into()),
        reason: input.reason,
        rule: rule.map(String::from),
        created_at: now,
        ..Event::default()
    };
    let id = host.store.moderate(group, &subject, &event);
    let id = id.map_err(internal)?;
    Ok(submit_report::Output::new(
        id.to_string(),
        Datetime::from_millis(now),
    ))
}

/// An appeal of a label or an ejection, by the account it is on or the
/// author of the record it is on, though they have left the group since:
/// it reopens the subject in the group's queue.
pub async fn submit_appeal(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<submit_appeal::Input>,
) -> Result<submit_appeal::Output, Error> {
    let group = input.group.as_str();
    group_of(&host, group)?;
    let subject = input.subject.as_str();
    if !owns(group, &me, subject) {
        return Err(invalid_subject("not your account, nor a record of yours"));
    }
    let appealable = host.store.appealable(group, subject);
    if !appealable.map_err(internal)? {
        return Err(Error::new(
            StatusCode::BAD_REQUEST,
            "NotAppealable",
            "the group has neither labelled nor ejected it",
        ));
    }
    // Counted as a report is: each asks the group's moderators to look.
    host.spend(&crate::limits::REPORTS, &me, 1)?;
    let now = now_millis();
    let event = Event {
        kind: "appeal".into(),
        actor: Some(me),
        note: input.note,
        created_at: now,
        ..Event::default()
    };
    let id = host.store.moderate(group, subject, &event);
    let id = id.map_err(internal)?;
    Ok(submit_appeal::Output::new(
        id.to_string(),
        Datetime::from_millis(now),
    ))
}

/// What the group did to the caller's account and records, or to the one
/// of them asked, the newest first unless asked, a page at a time: no
/// report, tag or note, nor who did it. Theirs to read though they have
/// left the group.
pub async fn query_self_history(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Params(p): Params<query_self_history::Params>,
) -> Result<query_self_history::Output, Error> {
    let group = p.group.as_str();
    group_of(&host, group)?;
    let subjects = match p.subject.as_ref().map(|s| s.as_str()) {
        None => host.store.subjects_of(group, &me).map_err(internal)?,
        Some(s) if owns(group, &me, s) => vec![s.to_string()],
        Some(_) => return Err(invalid_subject("not your account, nor a record of yours")),
    };
    let limit = page_of(p.limit);
    let newest = sort_of(&p.sort, &["newest", "oldest"])? == "newest";
    let after = after_event(p.cursor.as_deref())?;
    let events = host
        .store
        .own_events(group, &subjects, newest, after, limit);
    let events = events.map_err(internal)?;
    let views = events.iter().map(|(s, e)| event_view(s, e, None));
    let mut out = query_self_history::Output::new(views.collect::<Result<_, _>>()?);
    if events.len() == limit as usize
        && let Some((_, last)) = events.last()
    {
        out.cursor = Some(last.seq.to_string());
    }
    Ok(out)
}

/// A label a group defines for itself, or a tag a moderator gives a
/// subject: lowercase letters and hyphens, as atproto has a labeler's own
/// values; never one of the values atproto defines, which start with `!`.
fn is_own_label(label: &str) -> bool {
    !label.is_empty() && label.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
}

impl Host {
    /// The group's labeler, as its members space keeps it, and its
    /// policies' values and definitions, made lists where it had none.
    fn labeler_of(&self, group: &str) -> Result<Value, Error> {
        let members = members_space(group);
        let kept = self.group_record(group, &members, &format!("{NS}.labeler"), "self");
        let mut labeler = kept.map_err(internal)?.unwrap_or_default();
        for key in ["labelValues", "labelValueDefinitions"] {
            if !labeler["policies"][key].is_array() {
                labeler["policies"][key] = json!([]);
            }
        }
        Ok(labeler)
    }

    /// `labeler` put back whole, as the group, after `change` to its
    /// policies' values and definitions.
    async fn relabel(
        &self,
        group: &str,
        mut labeler: Value,
        change: impl FnOnce(&mut Vec<Value>, &mut Vec<Value>),
    ) -> Result<(), Error> {
        let policies = labeler["policies"].as_object_mut().expect("made an object");
        let mut values = policies["labelValues"].take();
        let mut definitions = policies["labelValueDefinitions"].take();
        change(
            values.as_array_mut().expect("made a list"),
            definitions.as_array_mut().expect("made a list"),
        );
        policies.insert("labelValues".into(), values);
        policies.insert("labelValueDefinitions".into(), definitions);
        let write = Write::Update {
            collection: format!("{NS}.labeler"),
            rkey: "self".into(),
            value: labeler,
        };
        self.space_write(group, &members_space(group), &[write])
            .await?;
        Ok(())
    }
}

/// Defines one of the group's own labels, or changes one it defines, in
/// its labeler, the label among the values it applies. A change replaces
/// how apps show it but only the name and description in the given
/// language: the definition keeps its other languages, in their order,
/// and a new language goes after them.
pub async fn put_label_definition(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<put_label_definition::Input>,
) -> Result<put_label_definition::Output, Error> {
    let group = input.group.as_str();
    host.moderator(&me, group, "group.configure")?;
    let label = input.label.as_str();
    if !is_own_label(label) {
        return Err(invalid("label is lowercase letters and hyphens"));
    }
    let lang = match input.lang {
        Some(lang) => lang,
        None => kept("en")?,
    };
    let labeler = host.labeler_of(group)?;
    let kept_locales = labeler["policies"]["labelValueDefinitions"]
        .as_array()
        .and_then(|ds| ds.iter().find(|d| d["identifier"] == label))
        .map(|d| lex::typed(d["locales"].clone()));
    let mut locales: Vec<LabelValueDefinitionStrings> =
        kept_locales.transpose()?.unwrap_or_default();
    let same = locales.iter_mut().find(|l| l.lang == lang);
    let locale = LabelValueDefinitionStrings::new(lang, input.name, input.description);
    match same {
        Some(same) => *same = locale,
        None => locales.push(locale),
    }
    let or = |asked: Option<String>, unless: &str| asked.unwrap_or_else(|| unless.into());
    let severity = or(input.severity, "inform");
    let blurs = or(input.blurs, "none");
    let mut definition = LabelValueDefinition::new(label.into(), severity, blurs, locales);
    definition.default_setting = Some(or(input.default_setting, "warn"));
    definition.adult_only = input.adult_only.filter(|adult| *adult);
    let defined = serde_json::to_value(&definition).map_err(Error::internal_from)?;
    let change = |values: &mut Vec<Value>, definitions: &mut Vec<Value>| {
        if !values.contains(&json!(label)) {
            values.push(json!(label));
        }
        definitions.retain(|d| d["identifier"] != label);
        definitions.push(defined);
    };
    host.relabel(group, labeler, change).await?;
    Ok(definition)
}

/// Stops defining one of the group's own labels: its definition, and the
/// value among those it applies. Labels already applied stay.
pub async fn delete_label_definition(
    State(host): State<Arc<Host>>,
    Extension(Member(me)): Extension<Member>,
    Sent(input): Sent<delete_label_definition::Input>,
) -> Result<delete_label_definition::Output, Error> {
    let group = input.group.as_str();
    host.moderator(&me, group, "group.configure")?;
    let label = input.label.as_str();
    if !is_own_label(label) {
        return Err(invalid("label is lowercase letters and hyphens"));
    }
    let labeler = host.labeler_of(group)?;
    let change = |values: &mut Vec<Value>, definitions: &mut Vec<Value>| {
        values.retain(|v| v != label);
        definitions.retain(|d| d["identifier"] != label);
    };
    host.relabel(group, labeler, change).await?;
    Ok(delete_label_definition::Output::new())
}
