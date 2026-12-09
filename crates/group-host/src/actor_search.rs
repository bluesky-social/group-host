//! Finding an account by what is typed of its handle, for the console's
//! handle fields (`org.atgrp.internal.searchActors`), anyone may ask, as the
//! sign-in field does before anyone has.
//!
//! Where it looks is `ACTOR_SEARCH`. On the network everyone is on, a
//! typeahead service that knows all of it (typeahead.waow.tech), asked by
//! the host so that what is typed goes from one server, not each browser.
//! On a network of its own, whose directory is not plc.directory, the
//! handles its directory names: every DID's `alsoKnownAs` in the
//! directory's `/export`, read a page at a time and kept for a minute.

use crate::Host;
use crate::schema::org::atgrp::internal::search_actors::{self, Actor};
use atproto::did;
use atproto_server::Error;
use atproto_server::lexicon::Params;
use axum::extract::State;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the directory's handles are kept before it is read again.
pub const KEPT_FOR: Duration = Duration::from_secs(60);

/// The most pages of the directory's export read at once, each as many
/// operations as it sends: a network of its own, not the whole one.
const PAGES_AT_MOST: usize = 50;

/// Each DID a directory names a handle for, and the handle.
type Named = Arc<Vec<(String, String)>>;

/// The handles a directory names, as last read, and when. Held while the
/// directory is read again, so callers at once share one read of it.
#[derive(Default)]
pub struct Handles(tokio::sync::Mutex<Option<(Instant, Named)>>);

impl Host {
    /// Every DID the directory names a handle for, and the handle: from the
    /// last read, if it is less than [`KEPT_FOR`] old. A read that never
    /// reached the directory is not kept, so the next caller tries again.
    async fn directory_handles(&self) -> Named {
        let mut kept = self.handles.0.lock().await;
        if let Some((_, handles)) = kept.as_ref().filter(|(at, _)| at.elapsed() < KEPT_FOR) {
            return handles.clone();
        }
        let mut reached = false;
        let mut last: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut after = String::new();
        for _ in 0..PAGES_AT_MOST {
            let url = format!("{}/export", self.config.plc_url);
            let asked = self
                .http
                .get(url)
                .query(&[("count", "1000"), ("after", &after)]);
            let Ok(res) = asked.send().await else {
                break;
            };
            reached = true;
            let text = res.text().await.unwrap_or_default();
            let lines: Vec<Value> = text
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect();
            let Some(end) = lines.last() else { break };
            after = end["createdAt"].as_str().unwrap_or_default().to_string();
            let live = lines.iter().filter(|e| e["nullified"] != true);
            for entry in live {
                let did = entry["did"].as_str().unwrap_or_default().to_string();
                // A tombstone, or an update naming none, names none.
                let handle = did::handle(&entry["operation"]).map(|h| h.to_ascii_lowercase());
                last.insert(did, handle);
            }
        }
        let handles: Vec<(String, String)> = last
            .into_iter()
            .filter_map(|(d, h)| Some((d, h?)))
            .collect();
        let handles = Arc::new(handles);
        if reached {
            *kept = Some((Instant::now(), handles.clone()));
        }
        handles
    }

    /// Who the directory names whose handle begins with `q`, then whose
    /// handle holds it, shortest first: at most `limit`.
    async fn in_directory(&self, q: &str, limit: usize) -> Vec<Actor> {
        let handles = self.directory_handles().await;
        let mut found: Vec<(bool, &String, &String)> = handles
            .iter()
            .filter(|(_, h)| h.contains(q))
            .map(|(d, h)| (!h.starts_with(q), h, d))
            .collect();
        found.sort_by_key(|(later, h, _)| (*later, h.len(), *h));
        let found = found.into_iter().take(limit);
        found
            .filter_map(|(_, h, d)| Some(Actor::new(d.parse().ok()?, h.parse().ok()?)))
            .collect()
    }

    /// Who the typeahead service at `url` says matches `q`: none, when it
    /// cannot say. One it names with no DID, or no handle that is one, is
    /// left out.
    async fn asking_service(&self, url: &str, q: &str, limit: usize) -> Vec<Actor> {
        let limit = limit.to_string();
        let asked = self.http.get(url).query(&[("q", q), ("limit", &limit)]);
        let said: Value = match asked.send().await {
            Ok(res) => res.json().await.unwrap_or_default(),
            Err(_) => Value::Null,
        };
        let actors = said["actors"].as_array().into_iter().flatten();
        let kept = |a: &Value| {
            let did = a["did"].as_str()?.parse().ok()?;
            let handle = a["handle"].as_str().filter(|h| *h != "handle.invalid")?;
            let mut actor = Actor::new(did, handle.parse().ok()?);
            actor.display_name = a["displayName"].as_str().map(String::from);
            actor.avatar = a["avatar"].as_str().map(str::parse).and_then(Result::ok);
            Some(actor)
        };
        actors.filter_map(kept).collect()
    }
}

pub async fn search_actors(
    State(host): State<Arc<Host>>,
    Params(p): Params<search_actors::Params>,
) -> Result<search_actors::Output, Error> {
    let q = p.q.trim().trim_start_matches('@').to_ascii_lowercase();
    // 1 to 25, as its lexicon holds it.
    let limit = p.limit as usize;
    let actors = match (q.chars().count() >= 2, host.config.actor_search.as_str()) {
        (false, _) => Vec::new(),
        (true, "plc") => host.in_directory(&q, limit).await,
        (true, url) => host.asking_service(url, &q, limit).await,
    };
    Ok(search_actors::Output::new(actors))
}
