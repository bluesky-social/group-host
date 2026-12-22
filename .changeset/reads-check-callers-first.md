---
default: patch
---

# The people methods and getServiceAuth check who calls first

`getViewer`, `getActor`, `getActorGroups` and `com.atproto.server.getServiceAuth` check who calls before their parameters, as the reference does: a call with no caller, or a token refused, is answered 401 for that even when a parameter is also wrong, where it was answered 400 for the parameter. The repo, sync, identity and server reads, `checkAddress`, `getBrand` and `searchActors`, which anyone may call, now answer their lexicons' types; what they answer is unchanged.
