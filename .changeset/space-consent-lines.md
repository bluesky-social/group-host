---
default: minor
---

# The approval page says which space each row is about, and what it allows

The approval page now lists an app's access to spaces as a PDS's consent page does: a line for each type of space, tagged Read, Write or Manage, under what the app would get and what it would not. Before, every space scope read "Use permissioned spaces", so a request granted in part showed the same words on both sides. Each type goes by the title its lexicon declares, and `org.atgrp.internal.getAuthorization` answers those declarations as `spaces`.
