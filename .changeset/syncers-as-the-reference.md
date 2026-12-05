---
default: patch
---

# Syncers are registered and told as atproto's reference PDS does

A syncer's endpoint is asked at its origin, so one with a path or a query confirms and hears of changes where it listens, and its confirmation must answer the challenge (16 random bytes in base32) as JSON. An endpoint the host won't ask, such as `ftp://` or a DID, fails `RegistrationNotConfirmed`, not `InvalidRequest`, and a space takes 64 registrations that haven't lapsed (`TooManyRegistrations`). `listWriters` no longer names each entry's `prevSpaceRev`. A notice that failed is first retried after 30 to 60 seconds, each wait cut by up to half at random, where it was 10 seconds. And deleting a space deleted already succeeds, telling no one again.
