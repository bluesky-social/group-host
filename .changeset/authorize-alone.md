---
default: minor
---

# Approving an app is a page of its own, over the host's background

The page an app's request is approved on is one card, without the console's header and footer: at its top, the host's name and logo and who is signed in, whose menu switches account, adds one or signs out. With one group to approve, Decline sits beside its button. "Technical details" and the operator's links are at the card's foot. `BACKGROUND_LIGHT_URL` and `BACKGROUND_DARK_URL` set the picture behind the card, served at `/img/background-light` and `/img/background-dark`, and `getBrand` names them as `backgrounds`.
