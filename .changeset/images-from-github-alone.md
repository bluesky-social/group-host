---
default: patch
---

# Release images are published to ghcr.io alone

From this version on, a release's image is `ghcr.io/bluesky-social/group-host:<version>`, and nowhere else. A deployment that pulls from the other registry the deploying guide named moves to it; the versions already published are there too, digest and all.
