---
default: patch
---

# Who calls is checked before what they sent

The methods that start and read groups, ask to join one, issue group tokens and moderate (`createGroup`, `getGroup`, `listMembers`, `getGroupAuth`, `listGroupTokens`, `revokeGroupToken`, `requestJoin`, `getJoinRequest`, `listJoinRequests`, `denyJoinRequest`, `cancelJoinRequest`, `org.atgrp.mod.*`, `putLabelDefinition`, `deleteLabelDefinition`, `getModSubjectBlob`) check who calls before the input, as the reference does: a call with no service auth, or a token refused, is answered 401 for that even when what it sent is also wrong, where it was answered 400 for the input.
