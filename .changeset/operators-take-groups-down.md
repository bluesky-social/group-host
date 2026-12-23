---
default: minor
---

# The host's operators can take a group down

`atgrp admin group takedown <group>` stops a group its own admins won't: nothing reads its repo or its spaces or writes as it, its refusals say `RepoTakendown`, relays are told `takendown`, and its admins can't switch it back on. `--undo` brings it back as it was, and nothing it holds is deleted meanwhile. Its admins may still delete it, or move it to another host that runs this version, which now takes in a group that is switched off or taken down where it leaves.
