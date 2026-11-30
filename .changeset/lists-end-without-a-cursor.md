---
default: patch
---

# A list's last page names no cursor

The last page of a list names no `cursor`, where it named `"cursor": null`, which a lexicon's `cursor`, a string, does not allow, so a client checking answers against the lexicons (as `@atproto/lex` does) refused it. That was `com.atproto.repo.listRecords`, `com.atproto.sync.listRepos` and `listBlobs`, `com.atproto.space.listRecords`, `listRepoOps` and `listBlobs`, `org.atgrp.listJoinRequests`, `org.atgrp.internal.listInvites` and `org.atgrp.internal.listSpaceRecords`.
