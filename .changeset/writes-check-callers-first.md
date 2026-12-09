---
default: patch
---

# Writing as a group checks who calls first

`com.atproto.repo.createRecord`, `putRecord`, `deleteRecord`, `applyWrites` and `uploadBlob`, the space record writes (`com.atproto.space.createRecord`, `putRecord`, `deleteRecord`, `applyWrites`, `clearRecords`), `com.atproto.server.getSession`, and `app.bsky.actor.getPreferences` and `putPreferences` for the group's own check the group session before the input, as the reference does: a call with no token, or a token refused, is answered 401 for that even when what it sent is also wrong, where it was answered 400 for the input. What they answer is unchanged.
