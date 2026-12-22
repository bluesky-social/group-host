---
default: minor
---

# Signing in names the console by its hostname

The console's OAuth client metadata is now at `/oauth-client-metadata.json`, not `/console/client-metadata.json`, so the consent screen of an account server like the reference one says `groups.example.com` rather than a whole URL. Its `client_name` is the host's `SERVICE_NAME` where that is set, for servers that show a name.

Upgrade the host and the console together: the console passes the new path on to the host. If your proxy names the paths it forwards one by one, add this one.

The console's client ID changes with it. Nobody is signed out, but an account server may ask people to approve the console again the next time they sign in.
