---
default: patch
---

# Moving an account here stops rather than leave behind a file it has

Moving an account here, from the console or with `atgrp account import`, went on without a file its server failed to send, so the account could move without some of its pictures and videos. Now a file that doesn't come stops the move before its server is asked for the code, saying how many files did not come: `UpstreamFailure` when its server failed to send one, so it can be started again, and `BlobTooLarge` for one larger than the host keeps. A file its server lists but no longer has, or sends as something else, is still left out, as it is lost there already.
