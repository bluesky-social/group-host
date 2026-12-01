---
default: patch
---

# Groups' handles can get certificates on demand

`/tls/ask` answers 200 for the address of a group that's on, such as `hikers.groups.example.com`, as well as for a group's own domain. So a proxy in front can get each handle's certificate the first time someone asks for it, with no wildcard certificate and no DNS credentials. Any other name under the handle domain, and the address of a switched-off group, still gets 404. `docs/deploying.md` shows the Caddyfile for it, and how to run the proxy on the machine itself rather than in docker.
