---
default: patch
---

# The space and memberspace methods check who calls first

The `com.atproto.space` and `com.atproto.memberspace` methods a group session calls, a space's reads, `listWriters`, `listSpaceRecords` and `getSpaceBlob` check who calls before their parameters or input, as the reference does: a call with no caller, or a token or space credential refused, is answered 401 for that even when a parameter is also wrong, where it was answered 400 for the parameter. What they answer is otherwise unchanged.
