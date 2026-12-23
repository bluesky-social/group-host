---
default: patch
---

# Keep space management within the granted space

Management grants follow their type, authority and key. Space policy grants apply within the space. Publishing to the public repo and uploading blobs require permissions from role records in the members space. Creators can put only permissions they already hold in a space's initial policy.

Some apps need people to sign in again. An app that asked for managing a space and writing its records in one permission (`space:…?collection=…&manage=…`) and signed in before this version still reads and manages the space, but its writes there are refused (`ScopeMissing`). Signing in to the group again fixes it, with the same scopes, as the host now grants each part on its own.
