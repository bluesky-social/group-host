---
default: patch
---

# A procedure with no output answers nothing, and a call made the wrong way is InvalidRequest

A procedure whose lexicon names no output (`updateSpace`, `deleteSpace`, `removeWriter`, `putMembers`, `removeMembers`, `importSpaceMeta`, `importRepo`, `notifyRepoUpdate`, `notifyCredentialsRevoked`, `leaveGroup`, `cancelJoinRequest`, `denyJoinRequest`) answers 200 with an empty body, where it answered `{}`, as atproto's reference PDS does. A query asked by POST, a procedure by GET, or input with no `Content-Type` or one the method does not take, is refused as 400 `InvalidRequest` with an XRPC error, where the space methods answered a bare 405 or 415.
