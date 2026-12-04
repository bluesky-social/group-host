---
default: minor
---

# Bluesky's apps keep a group's preferences

An app signed in as a group can now read and save its Bluesky preferences (saved feeds, muted words, content settings) with `app.bsky.actor.getPreferences` and `putPreferences`, which the host answers as an account's PDS does. Before, both answered `MethodNotImplemented`, and a Bluesky client signed in as a group couldn't load its feeds.
