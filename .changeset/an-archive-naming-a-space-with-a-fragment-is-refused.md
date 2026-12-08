---
default: patch
---

# An archive naming a space with a fragment is refused, as the reference PDS refuses it

A space meta archive or a repo's STAR archive whose space carries a fragment (`at:space/<did>/<type>/<key>#/x`) failed the request in the host. `com.atproto.space.importSpaceMeta` and `com.atproto.space.importRepo` now refuse it `400 InvalidSpaceUri` once the archive is read (for a repo, once it is the group's), as the reference PDS does, and keep nothing; so does `org.atgrp.internal.importAccountSpace` as an account moves here, and a group moving between hosts.
