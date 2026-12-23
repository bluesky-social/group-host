---
default: patch
---

# A group taken down as it moves in isn't switched on

If a host's operators took a group down while it was moving there, finishing the move told relays the group was active, then failed partway with its spaces never opened. The host now refuses to switch it on (`RepoTakendown`) until an operator restores it. Run `atgrp group move` again after that to finish.
