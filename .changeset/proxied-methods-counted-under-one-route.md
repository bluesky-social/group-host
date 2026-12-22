---
default: patch
---

# The proxied methods are counted under one route of their own

In the host's stats (`getStats`) and its log lines' `route`, a method it sends on through `atproto-proxy`, or has no route for, is under the route `/xrpc/{*rest}`, where it was `/xrpc/{nsid}`, and so is a path under `/xrpc/` of more than one segment, where it was `(unmatched)`. The host's methods are routed by atproto-server's `Methods` now, from the lexicons, and answer as before.
