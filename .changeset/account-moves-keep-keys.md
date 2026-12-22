---
default: minor
---

# An account moved here keeps the rotation keys you added to it

Moving an account here used to drop every rotation key on it. The Move page now lists the keys that aren't the old server's, and you pick which to keep. `atgrp account import` keeps them unless you pass `--keep-keys`. A move that's cut short, by a restart or a dropped connection, can be started again or cancelled, where before the account was stuck as already here. The Move page also says more plainly what happens to an account with a handle on its own domain.
