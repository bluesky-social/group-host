---
default: patch
---

# A crafted JSON body can no longer overflow the host's stack

serde_json moves to 1.0.157 for RUSTSEC-2026-0650 and RUSTSEC-2026-0649. With its `raw_value` feature on (axum turns it on), 1.0.154 could be made to nest past its depth limit by a JSON body naming `$serde_json::private::RawValue`, overflowing the stack of the process reading it. The host reads every request's JSON body, so upgrade.
