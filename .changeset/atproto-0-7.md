---
default: patch
---

# Built on atproto 0.7.0, atproto-client 0.12.0 and atproto-server 0.4.0; a moved account's unreadable space entries are left behind

The host and `atgrp` build on the new release. Moving an account here, in the console or with `atgrp account import`, reads its spaces and files through atproto-client's `space::Account`: each file is checked against its CID, and a space or file its server lists that cannot be read is left behind, logged by the host and printed by `atgrp` as a `left` line, rather than asked for. In the console, a space whose meta its server will not export fails the move with the server's own refusal rather than "exported nothing". A procedure an MCP tool asks of the host is read without a stated length, as one sent over HTTP/2 is.
