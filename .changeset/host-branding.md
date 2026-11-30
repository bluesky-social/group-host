---
default: minor
---

# A host's operator names it, and gives it a logo and links to their pages

`SERVICE_NAME`, `LOGO_URL`, `HOME_URL`, `PRIVACY_POLICY_URL`, `TERMS_OF_SERVICE_URL`, `SUPPORT_URL` and `CONTACT_EMAIL` say how the host shows itself. The console draws the name and logo in its header and its pages' titles, and links the operator's pages from its footer, reading them from the host by `org.atgrp.internal.getBrand`. The host serves its logo at `/img/host`, read as an app's logo is: only a PNG, JPEG, GIF or WebP image of at most 256 KiB. `describeServer` gives the privacy policy and terms of service as its `links`, and the email address as its `contact`. Unset, the console is Atmosphere Groups as before.
