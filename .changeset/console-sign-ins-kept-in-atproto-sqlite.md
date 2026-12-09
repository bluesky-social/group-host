---
default: patch
---

# The console's sign-ins are kept in atproto-sqlite's tables

The host's database now migrates with atproto-sqlite's stores, which keep the requests the console's sign-in waits on and the sessions of accounts being moved here, in place of `console_request` and `move_session`: a sign-in waiting as the host is upgraded begins again, and a move under way asks to sign in to its account again. Its schema's version is kept in `atproto_schema` from then on, not `PRAGMA user_version`, so a host started on this version can't go back to an older one on the same database. Its clients for other servers are atproto-client's public network, set as before.
