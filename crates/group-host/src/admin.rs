//! What the host's operators, the accounts `HOST_ADMINS` names, may read
//! of it: the lines it logged (`org.atgrp.internal.getLogs`) and how it is
//! used (`org.atgrp.internal.getStats`); and the writing of both, as it
//! serves. Who they admit as founders is `founders`.

use crate::Host;
use crate::group_api::Member;
use crate::logs::Asked;
use crate::schema::org::atgrp::internal::{get_logs, get_stats};
use crate::space_api::forbidden;
use crate::xrpc::internal;
use atproto::lex::typed;
use atproto_server::Error;
use atproto_server::lexicon::Params;
use axum::Extension;
use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often the lines logged and the counts are written.
pub const FLUSH: Duration = Duration::from_secs(1);

/// How often the oldest lines are let go.
const PRUNE: Duration = Duration::from_secs(60);

/// Who calls, who must be one of the host's operators: a [`Member`] that
/// `HOST_ADMINS` names, found first as `Member` is, then taken by the
/// handler as `Extension<Operator>`.
#[derive(Clone)]
pub struct Operator(pub String);

impl FromRequestParts<Arc<Host>> for Operator {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, host: &Arc<Host>) -> Result<Self, Error> {
        let Member(who) = Member::from_request_parts(parts, host).await?;
        if !host.config.host_admins.contains(&who) {
            return Err(forbidden("only this host's operators may do this"));
        }
        Ok(Operator(who))
    }
}

/// The lines `p` names, oldest first. The read is itself logged, `logs
/// read`, with who asked and for what.
pub async fn get_logs(
    State(host): State<Arc<Host>>,
    Extension(Operator(did)): Extension<Operator>,
    Params(p): Params<get_logs::Params>,
) -> Result<get_logs::Output, Error> {
    let asked = Asked {
        trace: p.trace,
        message: p.message,
        level: p.level,
        min_ms: p.min_ms,
        limit: p
            .limit
            .map(|n| u32::try_from(n).expect("the lexicon bounds it")),
    };
    tracing::info!(did, asked = asked.said(), "logs read");
    // What was logged up to now, this read's own line with it.
    let read = host.logs.flush().and_then(|()| host.logs.read(&asked));
    let lines = read.map_err(internal)?;
    let lines = lines.into_iter().map(get_logs::Line::new).collect();
    Ok(get_logs::Output::new(lines))
}

/// How the host was used over the last `days` days (7 unless asked),
/// and what it holds.
pub async fn get_stats(
    State(host): State<Arc<Host>>,
    Extension(_): Extension<Operator>,
    Params(p): Params<get_stats::Params>,
) -> Result<get_stats::Output, Error> {
    let counted = host.stats.flush().map_err(anyhow::Error::from);
    let days = u32::try_from(p.days).expect("the lexicon bounds it");
    let now = crate::time::now_millis();
    let report = counted.and_then(|()| host.stats.report(&host.store, days, now));
    let report = report.map_err(internal)?;
    Ok(typed(report)?)
}

/// Writes the lines logged and the counts every `every`, and lets go of
/// the oldest lines every [`PRUNE`], at once the first time.
pub async fn keeping(host: Arc<Host>, every: Duration) {
    let mut pruned: Option<Instant> = None;
    loop {
        wrote("logs", host.logs.flush());
        wrote("stats", host.stats.flush());
        if pruned.is_none_or(|t| t.elapsed() >= PRUNE) {
            wrote("logs", host.logs.prune());
            pruned = Some(Instant::now());
        }
        tokio::time::sleep(every).await;
    }
}

/// Says, to stderr alone, why `what` was not written: it is written
/// with the next.
pub fn wrote(what: &str, done: rusqlite::Result<()>) {
    if let Err(err) = done {
        eprintln!("{what} not kept: {err:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_was_not_kept() {
        wrote("logs", Ok(()));
        wrote("logs", Err(rusqlite::Error::InvalidQuery));
    }
}
