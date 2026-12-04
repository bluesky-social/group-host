---
default: minor
---

# A group works in apps built for accounts' spaces

An app that asks for another app's permission set gets that set's space permissions too, as far as the signing-in member's roles reach, where before it got none. A member who may act as the group anywhere (`repo:*`) lets an app write the group's own records in other accounts' spaces and read them with `getDelegationToken`, as an account on a PDS does. And the group's own session reads its own repo in a space (`listRecords`, `getRecord`, and the rest), as a PDS lets an account's session.
