---
default: patch
---

# The space policy methods answer as atproto's do

Another account's space is refused `NotAuthorized` (400) by `getSpace`, `updateSpace`, `removeWriter`, `putMembers`, `removeMembers`, `listMembers`, `exportSpaceMeta`, `importSpaceMeta` and `deleteSpace`, once the scope reaches it, rather than `SpaceNotFound`. Each checks in atproto's order: a query's malformed `space` is `InvalidRequest` before its token is read, and `updateSpace` reads the policy before looking for the space. `removeWriter` refuses a `repo` that is no DID. `importSpaceMeta` reads the policy before the members, names a policy with no `$type` or one its lexicon refuses `InvalidSpaceMeta`, refuses a member with no `$type`, and keeps each writer's `spaceRev` as the archive gives it. Setting a published policy or members again makes a commit, even unchanged. A managing app answering `checkAccess` with JSON under another `Content-Type` is `UpstreamFailure`.
