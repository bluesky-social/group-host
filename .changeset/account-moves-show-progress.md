---
default: minor
---

# The Move page shows how far an account's copy is

Moving an account here from the console used to hold the page until everything was copied, and a large account could take longer than the connection lasted. The host now copies it on its own while the page shows how many files and spaces are done. You can leave and come back, or cancel partway, and if the copy fails the page says why. `startAccountMove` answers once the copy has begun, without its counts, and `getAccountMove` says how far it is.
