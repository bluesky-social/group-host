---
default: patch
---

# Records are checked as the reference PDS checks them

The host is built on atproto 0.8.1, atproto-client 0.14 and atproto-server 0.6. A record of the host's own collections an app writes as a group, and a space's policy, are held to their lexicons as the reference PDS holds a write: a `cid` must be a real CID, written the way the reference writes it, and a blob ref must be the whole `{$type, ref, mimeType, size}` with a raw CID, so the legacy `{cid, mimeType}` shape and placeholder CIDs are refused (`400 InvalidRequest`). A delegation token whose issuer is no DID is refused before anything is looked up.
