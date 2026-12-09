---
default: patch
---

# Every method is checked against its lexicon

The `com.atproto.*` methods the host answers (repos, sync, sessions, spaces, members, `describeServer`, `resolveHandle`) and `app.bsky.actor.getPreferences` and `putPreferences` are now checked against their lexicons before the host answers them, as `org.atgrp.*` methods already were and as the reference PDS checks them: a call with a bad or missing parameter, or input its lexicon doesn't describe, is refused `400 InvalidRequest` in the check's words before anything else. A call the reference PDS takes is still taken.
