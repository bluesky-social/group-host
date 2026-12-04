---
default: minor
---

# An app signed in as a group lists its spaces

`com.atproto.space.listSpaces` answers as a PDS does: the spaces the group has a repo in, each with its revision and digest, and the space's revision in the group's own. An app's scope and its member's roles decide which spaces show. Before, the host answered `MethodNotImplemented`, and apps such as Colibri took that to mean the server has no spaces.
