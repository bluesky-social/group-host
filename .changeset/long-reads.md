---
default: patch
---

# Moving an account brings its large files, however slowly its server sends them

Moving an account here, or a group from another host, copied each file and repo with the 10 seconds the host gives any call to another server, so a video of tens of MB from a server sending a few MB a second was cut off and left behind. Files and repos copied, and a group's files read from its writers' servers, are now waited on for up to 10 minutes while they keep coming, and given up on only once their server is silent for 10 seconds.
