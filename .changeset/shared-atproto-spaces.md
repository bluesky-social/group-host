---
default: patch
---

# Spaces, repos and syncers reached through atproto-client

The host reads its groups' spaces at their writers' PDSes, copies an account's or a group's repo and files when it moves here, and tells syncers, PDSes and relays what changed, through the shared `atproto-client` crate's space, sync and XRPC clients. A repo is asked for as STAR-lite, zstd'd, where its host serves one, and a CAR otherwise. A syncer confirming its registration must answer with a success, and a failure to read another server now names the method and the error it answered (`getRepo: RepoNotFound (404): …`).
