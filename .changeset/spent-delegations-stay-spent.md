---
default: patch
---

# A spent delegation token stays spent

A delegation token traded at `com.atproto.space.authorizeSpaceSync` is kept as spent until it lapses, so it buys one credential. It was forgotten at the next signed-in app's call, and could be traded again.
