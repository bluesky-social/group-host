---
default: patch
---

# Every method is now served by its type

The host's last methods served outside atproto-server's typed methods (blobs, CAR and STAR downloads, uploads and archive imports, Bluesky preferences, and the firehose) are now typed, on atproto 0.8.2 and atproto-server 0.6.3, and answer as before but for three things. The firehose (`com.atproto.sync.subscribeRepos`) refuses a parameter its lexicon refuses (`cursor=x`) with an `InvalidRequest` error frame once the socket is open, where it answered 400 before opening it, and closes the socket (1008, the error's name) after any error frame, `FutureCursor` included, as the reference does. `app.bsky.actor.putPreferences` for the group's own answers 200 with an empty body, as every procedure with no output does, where it answered `{}`. And a file kept with a type that is a bare extension, one copied from another server or an archive that named it `png`, is sent as that extension's type (`image/png`), and one kept with no type as `application/octet-stream`, as the reference PDS sends them.
