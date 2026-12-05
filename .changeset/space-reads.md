---
default: patch
---

# Space reads and imports answer as a PDS does

`importRepo` takes the group's repo in another account's space, its own archive of one included, where it answered `SpaceNotFound`, and an import starts the repo's `listRepoOps` over from it, as a new commit even when nothing changed. A read of the group's own repo in a space with an `Accept-Signature` that asks for no MAC (tagged otherwise, or empty) is answered without one instead of refused, and the four reads that vouch vary with `Accept-Signature` when they refuse, too. A `listRecords` cursor must be a record's URI in the repo asked. `getBlob` in a space answers as a download, `Content-Disposition: attachment` named for the blob's CID.
