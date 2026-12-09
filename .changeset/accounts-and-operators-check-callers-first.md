---
default: patch
---

# The remaining group, account and operator methods check who calls first

Every `org.atgrp.*` method that needs a caller now checks who calls before the input, as the reference does: leaving a group; switching one off, on or deleting it; its handle, domain, recovery keys, app passwords, invites, connected apps and sign-in approvals; moving it to another host, and an account here (`migrate*` but `migrateExport`, `checkImport`, `importAccount`, `importAccountSpace`, `completeImport`, `*AccountMove`); `provisionGroup`; founders and invite codes; and the operators' `getLogs` and `getStats`. So do `com.atproto.server.refreshSession` and `deleteSession`, by their refresh token. A call with no caller, or a token refused, is answered 401 for that even when what it sent is also wrong, where it was answered 400 for the input; and an operator's method called by someone who isn't one is 403 whatever it sent. `deleteSession` now answers an empty body, as the reference does, where it answered `{}`.
