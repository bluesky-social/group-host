---
default: minor
---

# A group signed in to Bluesky's app can set its birth date

`app.bsky.actor.putPreferences` keeps a birth date (`personalDetailsPref`) rather than refusing it, and `getPreferences` reads it back with the age it makes (`declaredAgePref`), so Bluesky's app no longer stops a group signed in with an app password at its birthdate prompt.
