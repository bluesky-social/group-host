---
default: patch
---

# Clearing a space's records starts its log over, and a space never made reads as empty

`com.atproto.space.clearRecords` now starts the group's repo's `listRepoOps` over from the clearing commit, as a PDS does. The group's own session reading its repo in a space of its own that was never made gets `RecordNotFound` or `RepoNotFound`, as on a PDS, where it got `SpaceNotFound`.
