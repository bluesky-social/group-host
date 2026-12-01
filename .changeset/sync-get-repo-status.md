---
default: minor
---

# `com.atproto.sync.getRepoStatus` answered for the groups the host holds

The host answers `com.atproto.sync.getRepoStatus` as a PDS does: an active group with `active: true` and its `rev`, a switched-off one with `active: false` and `status: deactivated`, and a deleted one, gone from the host, with `RepoNotFound`. An app can now tell when a group's account is deleted.
