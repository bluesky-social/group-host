//! The firehose, `com.atproto.sync.subscribeRepos`: every event the host
//! keeps, after a cursor if one is given, then each as it happens, over a
//! WebSocket. A frame is a header (`op` 1 and the event's `t`) then its
//! body, both DRISL; a refusal, a header of `op` -1 and an error body.
//! And the relays, asked to read it.

use crate::Host;
use crate::api::ANSWER_AT_MOST;
use crate::schema::com::atproto::sync::subscribe_repos;
use crate::store::Sequenced;
use atproto::stream::Frame;
use atproto::{Value, drisl};
use atproto_client::xrpc::Xrpc;
use atproto_server::Error;
use atproto_server::lexicon::Params;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use futures::stream::{self, Stream};
use serde::de::IgnoredAny;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

/// How many events are read from the database at a time.
const PAGE: u32 = 500;

/// How long between asking the relays to read the firehose.
pub const CRAWL_EVERY: Duration = Duration::from_secs(20 * 60);

const REQUEST_CRAWL: &str = "com.atproto.sync.requestCrawl";

/// Asks each relay `PDS_CRAWLERS` names to read the firehose
/// (`requestCrawl`), now and then every `every`, whether or not anything
/// was written. A relay that starts reading a host takes only the events
/// after it connects, so it must be reading before a group's first events
/// go out. One that stopped reading a host, as after failing to reach it a
/// while, reads it again only when asked; asking one that reads already
/// changes nothing.
pub async fn crawling(host: Arc<Host>, every: Duration) {
    let hostname = host.config.public_url.split("://").nth(1);
    let body = serde_json::json!({ "hostname": hostname.unwrap_or_default() });
    loop {
        for crawler in &host.config.crawlers {
            let relay = Xrpc::new(host.http.clone(), crawler).at_most(ANSWER_AT_MOST);
            let asked = relay.procedure::<IgnoredAny>(REQUEST_CRAWL, Some(&body), None);
            match asked.await {
                Ok(_) => tracing::info!(crawler, "asked the relay to crawl"),
                Err(e) => tracing::warn!(crawler, error = %e, "requestCrawl failed"),
            }
        }
        tokio::time::sleep(every).await;
    }
}

/// An event's frame: its header, then its body with its `seq`.
fn frame(event: &Sequenced) -> Vec<u8> {
    let body = drisl::decode(&event.body).expect("an event the host wrote");
    let mut body = body.into_map().unwrap_or_default();
    body.insert("seq".into(), Value::Integer(event.seq));
    let t = event.kind.clone();
    Frame::Message { t, body }.encode()
}

/// Served by `Methods::subscription_frames`, its frames sent as they are
/// and not checked against the lexicon, being the host's own events: each
/// is kept as the DRISL it is sent as, which a typed message would read
/// and write again by way of JSON. A reader that goes away is let go
/// while the stream waits for the next event, not at it. A cursor past
/// the last event is refused, `FutureCursor`, as an error frame.
pub async fn subscribe_repos(
    State(host): State<Arc<Host>>,
    Params(p): Params<subscribe_repos::Params>,
) -> Result<impl Stream<Item = Result<Bytes, Error>> + Send + 'static, Error> {
    // Told of new events from before the first read, so none goes unseen
    // between reading and waiting.
    let told = host.events.subscribe();
    let last = host.store.last_seq().unwrap_or_default();
    if p.cursor.is_some_and(|c| c > last) {
        let said = "Cursor in the future.";
        return Err(Error::new(StatusCode::BAD_REQUEST, "FutureCursor", said));
    }
    let following = Following {
        host,
        told,
        from: p.cursor.unwrap_or(last),
        page: Vec::new().into_iter(),
        waits: false,
    };
    let frames = stream::unfold(following, |mut f| async move {
        let frame = f.next().await;
        Some((Ok(frame), f))
    });
    Ok(frames)
}

/// Where a reader of the firehose is: the last event sent, those read and
/// not yet sent, and whether to wait to be told of more before reading
/// again.
struct Following {
    host: Arc<Host>,
    told: broadcast::Receiver<()>,
    from: i64,
    page: std::vec::IntoIter<Sequenced>,
    waits: bool,
}

impl Following {
    /// The next event's frame: of those read, else of the next page, read
    /// at once after a full one, or once told of more after one that was
    /// not.
    async fn next(&mut self) -> Bytes {
        loop {
            if let Some(event) = self.page.next() {
                self.from = event.seq;
                return frame(&event).into();
            }
            if self.waits {
                // A lagged receiver missed only wake-ups: the database has them.
                let _ = self.told.recv().await;
            }
            let events = self.host.store.events_after(self.from, PAGE);
            let events = events.unwrap_or_default();
            self.waits = events.len() < PAGE as usize;
            self.page = events.into_iter();
        }
    }
}
