---
default: minor
---

# A group keeps spaces under atproto's own policies

An app signed in as a group makes spaces under `com.atproto.personalspace.policy`, `com.atproto.memberspace.policy` and `com.atproto.managedspace.policy`, as it would for an account on any PDS. It keeps a memberspace's members with `putMembers`, `removeMembers` and `listMembers`; asks a managedspace's app with `checkAccess`; and admits apps by `clientAttestation` where `allowedApps` names them. An account moved here keeps such spaces as they were.
