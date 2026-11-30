---
default: patch
---

# Moving a group and revoking a token name their errors

The lexicons of `org.atgrp.internal.migratePrepare`, `migrateReceive`, `migrateComplete`, `migrateActivate` and `revokeGroupToken` now list the errors each answers beyond those any method may, with when, so a client can tell one refusal from another by its name: `NotController`, `NotAllowed`, `AlreadyHere`, `BadServiceJwt`, `HandleNotAvailable`, `SourceUnreadable`, `InvalidOperation`, `NotYet` and `NotFound`.
