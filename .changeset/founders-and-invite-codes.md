---
default: minor
---

# A host starts groups only for its founders, who join by invite code

A host is now closed by default: it starts groups, and takes in moved groups and accounts, only for its founders. Someone becomes a founder by redeeming an invite code, in the console's Start a group or Move pages or with `--invite-code` on `atgrp group create`, `group move` or `account import`, or by an operator adding them. Operators (`HOST_ADMINS`) are always founders. Operators make and disable codes with `atgrp admin invite-code` and add or remove founders with `atgrp admin founder`. `describeServer` answers `inviteCodeRequired`.

On upgrade:

- To keep a host open to anyone, set `INVITE_REQUIRED=false` (`GROUP_HOST_INVITE_REQUIRED=false` in compose).
- `GROUP_FOUNDERS` (`GROUP_HOST_FOUNDERS` in compose) is gone. Run `atgrp admin founder add <did>` for each DID it named.
