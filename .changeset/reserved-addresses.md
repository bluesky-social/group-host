---
default: minor
---

# An operator can hold back the addresses their deployment uses

`RESERVED_ADDRESSES` names labels under `HANDLE_DOMAIN` that no new group may take as its address, such as `www`, `pds` and `plc` when the deployment uses them for something else. `createGroup` and `provisionGroup` refuse one, and `checkAddress` says it is not available. A group that has its address keeps it. Compose sets it from `GROUP_HOST_RESERVED_ADDRESSES`.
