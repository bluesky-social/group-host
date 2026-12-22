---
default: patch
---

# checkImport no longer names a handle that isn't one for an address it refuses

`org.atgrp.internal.checkImport`, asked about an address that gives no label (`address=-`), still answers its `refused` `InvalidHandle`, but now leaves out `handle`, `address` and `label`, where it named `.groups.test` and the like, which is no handle. Its lexicon makes the three optional, and its answer is checked against it.
