---
default: patch
---

# `atgrp invite send --undo` with no invite waiting, and `rule set --rule` with no rule's key, say so

`atgrp invite send --undo` with no invite to the person waiting says there is no invite to undo, rather than asking the host to delete one with no key and reporting its `InviteNotFound`. `atgrp rule set --rule <key>` (and the `rule_set` and `rule_delete` tools) take an existing rule's key, a TID, as the usage now says, and refuse anything else before asking the host.
