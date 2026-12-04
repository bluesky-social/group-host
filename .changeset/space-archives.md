---
default: minor
---

# A group's space goes out and comes back as archives

An app signed in as a group exports a space's state with `com.atproto.space.exportSpaceMeta`, and brings it back with `importSpaceMeta` and the group's repo there with `importRepo`, as an account on any PDS carries a space between hosts.
