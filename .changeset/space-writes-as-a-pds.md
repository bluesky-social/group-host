---
default: patch
---

# Writes in a space are answered as a PDS answers them

The group's writes to its repo in a space follow atproto's PDS. Bodies are held to its sizes, 1,000,000 bytes for a write and 150 KiB for `deleteRecord` and `clearRecords` (`PayloadTooLargeError`), a record to 1 MiB of DRISL, and `importRepo` to 5 MiB (`PayloadTooLarge`). A record without a `$type` takes its collection's, and a whole number written `1e3` or `1000.0` is an integer. `validate: true` refuses a record of an unknown lexicon, and `validate: false` answers no `validationStatus`. Writing over a record fails `RecordAlreadyExists`, an update or delete of none in `applyWrites` `RecordNotFound`, a write in a space of the group's own that isn't there `SpaceNotFound`, and a write of a published policy or member record `InvalidRequest`.
