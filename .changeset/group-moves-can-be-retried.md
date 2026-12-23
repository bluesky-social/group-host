---
default: patch
---

# A group move that stops partway can be run again

If moving a group to another host stopped before it was handed over, by a restart, a dropped connection or a refusal from the PLC directory, the other host kept what it had and answered every later try with `AlreadyHere`. Run `atgrp group move` again and it now takes the group in afresh, with whatever changed since.
