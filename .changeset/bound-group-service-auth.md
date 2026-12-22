---
default: patch
---

# Group service auth stays within the app's RPC permissions

An OAuth app can request service auth without a method when it holds an explicit RPC wildcard for that exact external service. App passwords require a named method. The host reserves account administration, space and group methods for their own flows and rejects credentials addressed to the host or the signing group.
