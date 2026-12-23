---
default: patch
---

# An app writes only in the spaces its member could when they approved it

An app that asks to write in every space of a type now gets one permission for each space of that type where the member's roles let them, not one for all of them. A space the member gains later is the app's only once they approve it again. An admin, whose role holds the permission in every space, still gives it whole, and reading is granted as before.

Apps already signed in keep the permissions they have.
