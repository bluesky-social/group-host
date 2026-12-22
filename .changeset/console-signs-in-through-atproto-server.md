---
default: patch
---

# The console signs people in through atproto-server's sign-in

Signing in to the console, switching accounts, signing out and signing in to an account to move here now go through atproto-server's sign-in, at the same routes, with the same cookies and the same client key, so no one signed in is signed out. Each account's last sign-out moves into atproto-sqlite's `atproto_signed_out` as the host starts. `/console/login` also takes a form or JSON posted, lower-cases a handle and drops its `@`, and refuses a sign-in another site sent the browser to; `switch` and `logout` take JSON too, and their refusals are XRPC errors. A sign-in started to move an account is refused at the console's callback before its code is redeemed. A console on http or at a local name runs as a development client, its metadata served for a stand-in authorization server rather than answering 500, and a `CONSOLE_URL` with a path stops the host from starting.
