---
default: patch
---

# Every route answers any origin

A browser app signed in as a group can read its repo through the host, as from any PDS. `describeServer`, `describeRepo`, `getRecord`, `listRecords`, `resolveHandle`, the `sync` methods and the `org.atgrp.*` methods now answer any origin and their preflights, where before only the OAuth routes, the methods an app calls with a token, and a space's reads did. A refusal before a method's handler, such as a parameter its lexicon doesn't take, is readable from a page too. A preflight allows whichever headers it asks to send.
