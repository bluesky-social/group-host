---
default: patch
---

# A switched-off group no longer lists its spaces' writers

`listWriters` fails `RepoDeactivated` while the group is switched off, where an app given access before could go on asking for up to 10 minutes. A post made at the moment its account is taken down, or let back in, no longer undoes that until the next minute's check, and one space the check fails on no longer stops it reaching the rest: the failure is logged as a warning.
