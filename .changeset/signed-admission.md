---
default: minor
---

# An app the host trusts can make someone a founder

An operator can name apps in `FOUNDER_ISSUERS` (`GROUP_HOST_FOUNDER_ISSUERS` in compose), as comma-separated DIDs. Such an app signs a short-lived admission for a person, and redeeming it with `org.atgrp.internal.redeemAdmission` makes them a founder. An admission only works for the person it names. `listFounders` shows the app as who admitted them. Invite codes and `addFounder` work as before.
