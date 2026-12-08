---
default: patch
---

# A group imported or moved here takes no reserved address

`importAccount`, `startAccountMove` and `migrateReceive` refuse an address in `RESERVED_ADDRESSES` as `HandleNotAvailable`, and `checkImport` answers it as refused, as `createGroup` and `provisionGroup` already refuse one.
