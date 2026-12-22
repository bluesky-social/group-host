---
default: minor
---

# An account taken down is out of the group's spaces for every app

While a group's `!takedown` on an account is in force, the host tells apps syncing the spaces it covers that the account is no writer there (`repoRemoved` from `listWriters` and `notifySpaceUpdate`), so an app reading a public space, which can't read the members space, drops the account's posts too. What the account posts meanwhile stays out, a moderator can still review it, and all of it is back once the takedown is lifted or lapses. Takedowns from before the upgrade are followed within a minute of the host starting. The account stays a member, and the members space is left as it was.
