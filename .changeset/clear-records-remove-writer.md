---
default: minor
---

# An app acting as a group clears its records and removes a space's writers

An app signed in as a group can now call `com.atproto.space.clearRecords`, which deletes the group's records in a space (keeping its published policy), and `com.atproto.space.removeWriter`, which takes a DID out of the writer set of one of the group's spaces, as a PDS answers them for an account. Before, the host didn't answer either.
