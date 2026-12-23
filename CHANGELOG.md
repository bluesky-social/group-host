# Changelog

What changed in each version of the group host, its console and the
`opensocial` command for those who run and use them, from the change
files in `.changeset/` (see `knope.toml`).

## 0.16.0 (2026-12-23)

### Features

#### A group signed in to Bluesky's app can set its birth date

`app.bsky.actor.putPreferences` keeps a birth date (`personalDetailsPref`) rather than refusing it, and `getPreferences` reads it back with the age it makes (`declaredAgePref`), so Bluesky's app no longer stops a group signed in with an app password at its birthdate prompt.

#### An account moved here keeps the rotation keys you added to it

Moving an account here used to drop every rotation key on it. The Move page now lists the keys that aren't the old server's, and you pick which to keep. `atgrp account import` keeps them unless you pass `--keep-keys`. A move that's cut short, by a restart or a dropped connection, can be started again or cancelled, where before the account was stuck as already here. The Move page also says more plainly what happens to an account with a handle on its own domain.

#### The Move page shows how far an account's copy is

Moving an account here from the console used to hold the page until everything was copied, and a large account could take longer than the connection lasted. The host now copies it on its own while the page shows how many files and spaces are done. You can leave and come back, or cancel partway, and if the copy fails the page says why. `startAccountMove` answers once the copy has begun, without its counts, and `getAccountMove` says how far it is.

#### The host's operators can take a group down

`atgrp admin group takedown <group>` stops a group its own admins won't: nothing reads its repo or its spaces or writes as it, its refusals say `RepoTakendown`, relays are told `takendown`, and its admins can't switch it back on. `--undo` brings it back as it was, and nothing it holds is deleted meanwhile. Its admins may still delete it, or move it to another host that runs this version, which now takes in a group that is switched off or taken down where it leaves.

#### Signing in names the console by its hostname

The console's OAuth client metadata is now at `/oauth-client-metadata.json`, not `/console/client-metadata.json`, so the consent screen of an account server like the reference one says `groups.example.com` rather than a whole URL. Its `client_name` is the host's `SERVICE_NAME` where that is set, for servers that show a name.

Upgrade the host and the console together: the console passes the new path on to the host. If your proxy names the paths it forwards one by one, add this one.

The console's client ID changes with it. Nobody is signed out, but an account server may ask people to approve the console again the next time they sign in.

#### An account taken down is out of the group's spaces for every app

While a group's `!takedown` on an account is in force, the host tells apps syncing the spaces it covers that the account is no writer there (`repoRemoved` from `listWriters` and `notifySpaceUpdate`), so an app reading a public space, which can't read the members space, drops the account's posts too. What the account posts meanwhile stays out, a moderator can still review it, and all of it is back once the takedown is lifted or lapses. Takedowns from before the upgrade are followed within a minute of the host starting. The account stays a member, and the members space is left as it was.

### Fixes

#### The remaining group, account and operator methods check who calls first

Every `org.atgrp.*` method that needs a caller now checks who calls before the input, as the reference does: leaving a group; switching one off, on or deleting it; its handle, domain, recovery keys, app passwords, invites, connected apps and sign-in approvals; moving it to another host, and an account here (`migrate*` but `migrateExport`, `checkImport`, `importAccount`, `importAccountSpace`, `completeImport`, `*AccountMove`); `provisionGroup`; founders and invite codes; and the operators' `getLogs` and `getStats`. So do `com.atproto.server.refreshSession` and `deleteSession`, by their refresh token. A call with no caller, or a token refused, is answered 401 for that even when what it sent is also wrong, where it was answered 400 for the input; and an operator's method called by someone who isn't one is 403 whatever it sent. `deleteSession` now answers an empty body, as the reference does, where it answered `{}`.

#### A group taken down as it moves in isn't switched on

If a host's operators took a group down while it was moving there, finishing the move told relays the group was active, then failed partway with its spaces never opened. The host now refuses to switch it on (`RepoTakendown`) until an operator restores it. Run `atgrp group move` again after that to finish.

#### Every method is now served by its type

The host's last methods served outside atproto-server's typed methods (blobs, CAR and STAR downloads, uploads and archive imports, Bluesky preferences, and the firehose) are now typed, on atproto 0.8.2 and atproto-server 0.6.3, and answer as before but for three things. The firehose (`com.atproto.sync.subscribeRepos`) refuses a parameter its lexicon refuses (`cursor=x`) with an `InvalidRequest` error frame once the socket is open, where it answered 400 before opening it, and closes the socket (1008, the error's name) after any error frame, `FutureCursor` included, as the reference does. `app.bsky.actor.putPreferences` for the group's own answers 200 with an empty body, as every procedure with no output does, where it answered `{}`. And a file kept with a type that is a bare extension, one copied from another server or an archive that named it `png`, is sent as that extension's type (`image/png`), and one kept with no type as `application/octet-stream`, as the reference PDS sends them.

#### Group service auth stays within the app's RPC permissions

An OAuth app can request service auth without a method when it holds an explicit RPC wildcard for that exact external service. App passwords require a named method. The host reserves account administration, space and group methods for their own flows and rejects credentials addressed to the host or the signing group.

#### Keep space management within the granted space

Management grants follow their type, authority and key. Space policy grants apply within the space. Publishing to the public repo and uploading blobs require permissions from role records in the members space. Creators can put only permissions they already hold in a space's initial policy.

Some apps need people to sign in again. An app that asked for managing a space and writing its records in one permission (`space:…?collection=…&manage=…`) and signed in before this version still reads and manages the space, but its writes there are refused (`ScopeMissing`). Signing in to the group again fixes it, with the same scopes, as the host now grants each part on its own.

#### Who calls is checked before what they sent

The methods that start and read groups, ask to join one, issue group tokens and moderate (`createGroup`, `getGroup`, `listMembers`, `getGroupAuth`, `listGroupTokens`, `revokeGroupToken`, `requestJoin`, `getJoinRequest`, `listJoinRequests`, `denyJoinRequest`, `cancelJoinRequest`, `org.atgrp.mod.*`, `putLabelDefinition`, `deleteLabelDefinition`, `getModSubjectBlob`) check who calls before the input, as the reference does: a call with no service auth, or a token refused, is answered 401 for that even when what it sent is also wrong, where it was answered 400 for the input.

#### checkImport no longer names a handle that isn't one for an address it refuses

`org.atgrp.internal.checkImport`, asked about an address that gives no label (`address=-`), still answers its `refused` `InvalidHandle`, but now leaves out `handle`, `address` and `label`, where it named `.groups.test` and the like, which is no handle. Its lexicon makes the three optional, and its answer is checked against it.

#### Check OAuth redirect URIs

Clients must register valid redirect URIs. A pending sign-in request with an unusable redirect asks the member to start again.

#### The console's sign-ins are kept in atproto-sqlite's tables

The host's database now migrates with atproto-sqlite's stores, which keep the requests the console's sign-in waits on and the sessions of accounts being moved here, in place of `console_request` and `move_session`: a sign-in waiting as the host is upgraded begins again, and a move under way asks to sign in to its account again. Its schema's version is kept in `atproto_schema` from then on, not `PRAGMA user_version`, so a host started on this version can't go back to an older one on the same database. Its clients for other servers are atproto-client's public network, set as before.

#### The console signs people in through atproto-server's sign-in

Signing in to the console, switching accounts, signing out and signing in to an account to move here now go through atproto-server's sign-in, at the same routes, with the same cookies and the same client key, so no one signed in is signed out. Each account's last sign-out moves into atproto-sqlite's `atproto_signed_out` as the host starts. `/console/login` also takes a form or JSON posted, lower-cases a handle and drops its `@`, and refuses a sign-in another site sent the browser to; `switch` and `logout` take JSON too, and their refusals are XRPC errors. A sign-in started to move an account is refused at the console's callback before its code is redeemed. A console on http or at a local name runs as a development client, its metadata served for a stand-in authorization server rather than answering 500, and a `CONSOLE_URL` with a path stops the host from starting.

#### Every method is checked against its lexicon

The `com.atproto.*` methods the host answers (repos, sync, sessions, spaces, members, `describeServer`, `resolveHandle`) and `app.bsky.actor.getPreferences` and `putPreferences` are now checked against their lexicons before the host answers them, as `org.atgrp.*` methods already were and as the reference PDS checks them: a call with a bad or missing parameter, or input its lexicon doesn't describe, is refused `400 InvalidRequest` in the check's words before anything else. A call the reference PDS takes is still taken.

#### The firehose bounds what a reader can hold

`com.atproto.sync.subscribeRepos` reads at most 64 KiB of any message a reader sends, closes a reader who breaks the protocol with the close codes the reference uses (1002, 1007 or 1009), and gives a reader who never reads 10 seconds to take its close before letting the connection go. A blob kept with a bare type such as `png` is served as `image/png`, as the reference PDS serves it.

#### A group move that stops partway can be run again

If moving a group to another host stopped before it was handed over, by a restart, a dropped connection or a refusal from the PLC directory, the other host kept what it had and answered every later try with `AlreadyHere`. Run `atgrp group move` again and it now takes the group in afresh, with whatever changed since.

#### Release images are published to ghcr.io alone

From this version on, a release's image is `ghcr.io/bluesky-social/group-host:<version>`, and nowhere else. A deployment that pulls from the other registry the deploying guide named moves to it; the versions already published are there too, digest and all.

#### MCP clients sign in through atproto-server's MCP issuer

The MCP server's OAuth server at `/mcp` is now atproto-server's MCP issuer, its connections and the requests waiting on the console's approval page kept in atproto-sqlite's tables, and `tools/list` and `tools/call` are answered by atproto-server's MCP tools. An MCP client connected before is refused at its next call and authorizes again, as it does when a token is refused, and the member approves it once more on the console; clients registered before keep their client IDs. A client may now revoke its tokens at `/mcp/revoke` and bind them to a DPoP key; a refresh token used a second time, or a code tried wrongly, ends its connection; a request naming another `resource` is sent back `invalid_target`; a client metadata document must say `token_endpoint_auth_method` `none`; each tool is listed with MCP's hints; and a refused token's `WWW-Authenticate` names `Bearer` and `DPoP`. A request waiting on the approval page as the host is upgraded must be asked again.

#### A group's handle and domain are one part of its settings

A group's settings no longer show a Domain part beside Handle, with a second button for the same dialog. Once the group's handle is a domain of its own, Handle says where the group is served, and moves it to the domain or back.

#### The proxied methods are counted under one route of their own

In the host's stats (`getStats`) and its log lines' `route`, a method it sends on through `atproto-proxy`, or has no route for, is under the route `/xrpc/{*rest}`, where it was `/xrpc/{nsid}`, and so is a path under `/xrpc/` of more than one segment, where it was `(unmatched)`. The host's methods are routed by atproto-server's `Methods` now, from the lexicons, and answer as before.

#### The people methods and getServiceAuth check who calls first

`getViewer`, `getActor`, `getActorGroups` and `com.atproto.server.getServiceAuth` check who calls before their parameters, as the reference does: a call with no caller, or a token refused, is answered 401 for that even when a parameter is also wrong, where it was answered 400 for the parameter. The repo, sync, identity and server reads, `checkAddress`, `getBrand` and `searchActors`, which anyone may call, now answer their lexicons' types; what they answer is unchanged.

#### The space and memberspace methods check who calls first

The `com.atproto.space` and `com.atproto.memberspace` methods a group session calls, a space's reads, `listWriters`, `listSpaceRecords` and `getSpaceBlob` check who calls before their parameters or input, as the reference does: a call with no caller, or a token or space credential refused, is answered 401 for that even when a parameter is also wrong, where it was answered 400 for the parameter. What they answer is otherwise unchanged.

#### An app writes only in the spaces its member could when they approved it

An app that asks to write in every space of a type now gets one permission for each space of that type where the member's roles let them, not one for all of them. A space the member gains later is the app's only once they approve it again. An admin, whose role holds the permission in every space, still gives it whole, and reading is granted as before.

Apps already signed in keep the permissions they have.

#### A switched-off group no longer lists its spaces' writers

`listWriters` fails `RepoDeactivated` while the group is switched off, where an app given access before could go on asking for up to 10 minutes. A post made at the moment its account is taken down, or let back in, no longer undoes that until the next minute's check, and one space the check fails on no longer stops it reaching the rest: the failure is logged as a warning.

#### Writing as a group checks who calls first

`com.atproto.repo.createRecord`, `putRecord`, `deleteRecord`, `applyWrites` and `uploadBlob`, the space record writes (`com.atproto.space.createRecord`, `putRecord`, `deleteRecord`, `applyWrites`, `clearRecords`), `com.atproto.server.getSession`, and `app.bsky.actor.getPreferences` and `putPreferences` for the group's own check the group session before the input, as the reference does: a call with no token, or a token refused, is answered 401 for that even when what it sent is also wrong, where it was answered 400 for the input. What they answer is unchanged.

## 0.15.0 (2026-12-08)

### Features

#### An operator can hold back the addresses their deployment uses

`RESERVED_ADDRESSES` names labels under `HANDLE_DOMAIN` that no new group may take as its address, such as `www`, `pds` and `plc` when the deployment uses them for something else. `createGroup` and `provisionGroup` refuse one, and `checkAddress` says it is not available. A group that has its address keeps it. Compose sets it from `GROUP_HOST_RESERVED_ADDRESSES`.

### Fixes

#### An archive naming a space with a fragment is refused, as the reference PDS refuses it

A space meta archive or a repo's STAR archive whose space carries a fragment (`at:space/<did>/<type>/<key>#/x`) failed the request in the host. `com.atproto.space.importSpaceMeta` and `com.atproto.space.importRepo` now refuse it `400 InvalidSpaceUri` once the archive is read (for a repo, once it is the group's), as the reference PDS does, and keep nothing; so does `org.atgrp.internal.importAccountSpace` as an account moves here, and a group moving between hosts.

#### Records are checked as the reference PDS checks them

The host is built on atproto 0.8.1, atproto-client 0.14 and atproto-server 0.6. A record of the host's own collections an app writes as a group, and a space's policy, are held to their lexicons as the reference PDS holds a write: a `cid` must be a real CID, written the way the reference writes it, and a blob ref must be the whole `{$type, ref, mimeType, size}` with a raw CID, so the legacy `{cid, mimeType}` shape and placeholder CIDs are refused (`400 InvalidRequest`). A delegation token whose issuer is no DID is refused before anything is looked up.

#### A group imported or moved here takes no reserved address

`importAccount`, `startAccountMove` and `migrateReceive` refuse an address in `RESERVED_ADDRESSES` as `HandleNotAvailable`, and `checkImport` answers it as refused, as `createGroup` and `provisionGroup` already refuse one.

#### A crafted JSON body can no longer overflow the host's stack

serde_json moves to 1.0.157 for RUSTSEC-2026-0650 and RUSTSEC-2026-0649. With its `raw_value` feature on (axum turns it on), 1.0.154 could be made to nest past its depth limit by a JSON body naming `$serde_json::private::RawValue`, overflowing the stack of the process reading it. The host reads every request's JSON body, so upgrade.

## 0.14.0 (2026-12-05)

### Features

#### A group works in apps built for accounts' spaces

An app that asks for another app's permission set gets that set's space permissions too, as far as the signing-in member's roles reach, where before it got none. A member who may act as the group anywhere (`repo:*`) lets an app write the group's own records in other accounts' spaces and read them with `getDelegationToken`, as an account on a PDS does. And the group's own session reads its own repo in a space (`listRecords`, `getRecord`, and the rest), as a PDS lets an account's session.

### Fixes

#### Clearing a space's records starts its log over, and a space never made reads as empty

`com.atproto.space.clearRecords` now starts the group's repo's `listRepoOps` over from the clearing commit, as a PDS does. The group's own session reading its repo in a space of its own that was never made gets `RecordNotFound` or `RepoNotFound`, as on a PDS, where it got `SpaceNotFound`.

#### A procedure with no output answers nothing, and a call made the wrong way is InvalidRequest

A procedure whose lexicon names no output (`updateSpace`, `deleteSpace`, `removeWriter`, `putMembers`, `removeMembers`, `importSpaceMeta`, `importRepo`, `notifyRepoUpdate`, `notifyCredentialsRevoked`, `leaveGroup`, `cancelJoinRequest`, `denyJoinRequest`) answers 200 with an empty body, where it answered `{}`, as atproto's reference PDS does. A query asked by POST, a procedure by GET, or input with no `Content-Type` or one the method does not take, is refused as 400 `InvalidRequest` with an XRPC error, where the space methods answered a bare 405 or 415.

#### Space delegation tokens and notifications are checked as the reference checks them

`authorizeSpaceSync` spends a delegation token the moment it verifies, so one refused afterwards (for another space, a space never made, or a reader the space doesn't let in) can't be traded again. It no longer reads a token's `iat`, and takes one whose `exp` is up to an hour ahead. An empty `delegationToken` or `clientAttestation` is as none, either one given as anything but a string is `InvalidRequest`, and so is a `credentialKey` written uncompressed. The credentials and tokens the host signs carry a 32-digit `jti`.

`notifyRepoUpdate` and `notifyCredentialsRevoked` refuse a token from a service of the account (`did#fragment`) rather than the account itself, and an OAuth token, refresh token or DPoP proof (`BadJwtType`). Service auth everywhere answers the reference's error names: `MissingJwt`, `JwtExpired`, `BadJwtSignature`, `AuthenticationRequired` for a signer whose key can't be read, and 400 `InvalidToken` for an `Authorization` header that isn't two words or names an unknown scheme. A space credential sent so is refused the same way, and one signed by no DID is `BadJwt`.

#### The space policy methods answer as atproto's do

Another account's space is refused `NotAuthorized` (400) by `getSpace`, `updateSpace`, `removeWriter`, `putMembers`, `removeMembers`, `listMembers`, `exportSpaceMeta`, `importSpaceMeta` and `deleteSpace`, once the scope reaches it, rather than `SpaceNotFound`. Each checks in atproto's order: a query's malformed `space` is `InvalidRequest` before its token is read, and `updateSpace` reads the policy before looking for the space. `removeWriter` refuses a `repo` that is no DID. `importSpaceMeta` reads the policy before the members, names a policy with no `$type` or one its lexicon refuses `InvalidSpaceMeta`, refuses a member with no `$type`, and keeps each writer's `spaceRev` as the archive gives it. Setting a published policy or members again makes a commit, even unchanged. A managing app answering `checkAccess` with JSON under another `Content-Type` is `UpstreamFailure`.

#### Space reads and imports answer as a PDS does

`importRepo` takes the group's repo in another account's space, its own archive of one included, where it answered `SpaceNotFound`, and an import starts the repo's `listRepoOps` over from it, as a new commit even when nothing changed. A read of the group's own repo in a space with an `Accept-Signature` that asks for no MAC (tagged otherwise, or empty) is answered without one instead of refused, and the four reads that vouch vary with `Accept-Signature` when they refuse, too. A `listRecords` cursor must be a record's URI in the repo asked. `getBlob` in a space answers as a download, `Content-Disposition: attachment` named for the blob's CID.

#### Writes in a space are answered as a PDS answers them

The group's writes to its repo in a space follow atproto's PDS. Bodies are held to its sizes, 1,000,000 bytes for a write and 150 KiB for `deleteRecord` and `clearRecords` (`PayloadTooLargeError`), a record to 1 MiB of DRISL, and `importRepo` to 5 MiB (`PayloadTooLarge`). A record without a `$type` takes its collection's, and a whole number written `1e3` or `1000.0` is an integer. `validate: true` refuses a record of an unknown lexicon, and `validate: false` answers no `validationStatus`. Writing over a record fails `RecordAlreadyExists`, an update or delete of none in `applyWrites` `RecordNotFound`, a write in a space of the group's own that isn't there `SpaceNotFound`, and a write of a published policy or member record `InvalidRequest`.

#### A spent delegation token stays spent

A delegation token traded at `com.atproto.space.authorizeSpaceSync` is kept as spent until it lapses, so it buys one credential. It was forgotten at the next signed-in app's call, and could be traded again.

#### Syncers are registered and told as atproto's reference PDS does

A syncer's endpoint is asked at its origin, so one with a path or a query confirms and hears of changes where it listens, and its confirmation must answer the challenge (16 random bytes in base32) as JSON. An endpoint the host won't ask, such as `ftp://` or a DID, fails `RegistrationNotConfirmed`, not `InvalidRequest`, and a space takes 64 registrations that haven't lapsed (`TooManyRegistrations`). `listWriters` no longer names each entry's `prevSpaceRev`. A notice that failed is first retried after 30 to 60 seconds, each wait cut by up to half at random, where it was 10 seconds. And deleting a space deleted already succeeds, telling no one again.

## 0.13.0 (2026-12-04)

### Features

#### An app acting as a group clears its records and removes a space's writers

An app signed in as a group can now call `com.atproto.space.clearRecords`, which deletes the group's records in a space (keeping its published policy), and `com.atproto.space.removeWriter`, which takes a DID out of the writer set of one of the group's spaces, as a PDS answers them for an account. Before, the host didn't answer either.

#### An app signed in as a group lists its spaces

`com.atproto.space.listSpaces` answers as a PDS does: the spaces the group has a repo in, each with its revision and digest, and the space's revision in the group's own. An app's scope and its member's roles decide which spaces show. Before, the host answered `MethodNotImplemented`, and apps such as Colibri took that to mean the server has no spaces.

#### A group's space goes out and comes back as archives

An app signed in as a group exports a space's state with `com.atproto.space.exportSpaceMeta`, and brings it back with `importSpaceMeta` and the group's repo there with `importRepo`, as an account on any PDS carries a space between hosts.

#### A group keeps spaces under atproto's own policies

An app signed in as a group makes spaces under `com.atproto.personalspace.policy`, `com.atproto.memberspace.policy` and `com.atproto.managedspace.policy`, as it would for an account on any PDS. It keeps a memberspace's members with `putMembers`, `removeMembers` and `listMembers`; asks a managedspace's app with `checkAccess`; and admits apps by `clientAttestation` where `allowedApps` names them. An account moved here keeps such spaces as they were.

## 0.12.0 (2026-12-04)

### Features

#### Bluesky's apps keep a group's preferences

An app signed in as a group can now read and save its Bluesky preferences (saved feeds, muted words, content settings) with `app.bsky.actor.getPreferences` and `putPreferences`, which the host answers as an account's PDS does. Before, both answered `MethodNotImplemented`, and a Bluesky client signed in as a group couldn't load its feeds.

## 0.11.0 (2026-12-04)

### Features

#### An app the host trusts can make someone a founder

An operator can name apps in `FOUNDER_ISSUERS` (`GROUP_HOST_FOUNDER_ISSUERS` in compose), as comma-separated DIDs. Such an app signs a short-lived admission for a person, and redeeming it with `org.atgrp.internal.redeemAdmission` makes them a founder. An admission only works for the person it names. `listFounders` shows the app as who admitted them. Invite codes and `addFounder` work as before.

#### The approval page says which space each row is about, and what it allows

The approval page now lists an app's access to spaces as a PDS's consent page does: a line for each type of space, tagged Read, Write or Manage, under what the app would get and what it would not. Before, every space scope read "Use permissioned spaces", so a request granted in part showed the same words on both sides. Each type goes by the title its lexicon declares, and `org.atgrp.internal.getAuthorization` answers those declarations as `spaces`.

### Fixes

#### Signing in no longer opens iCloud Passwords over the handle list

The sign-in dialog's handle field no longer reads as a login's username to the iCloud Passwords extension in Chrome, so its menu no longer covers the accounts that match what is typed.

#### Signing in no longer opens a password menu over the handle list

The handle field asks browsers and password managers not to fill it, so Safari's "Manage Passwords" menu no longer covers the accounts that match what is typed.

## 0.10.0 (2026-12-02)

### Features

#### A host starts groups only for its founders, who join by invite code

A host is now closed by default: it starts groups, and takes in moved groups and accounts, only for its founders. Someone becomes a founder by redeeming an invite code, in the console's Start a group or Move pages or with `--invite-code` on `atgrp group create`, `group move` or `account import`, or by an operator adding them. Operators (`HOST_ADMINS`) are always founders. Operators make and disable codes with `atgrp admin invite-code` and add or remove founders with `atgrp admin founder`. `describeServer` answers `inviteCodeRequired`.

On upgrade:

- To keep a host open to anyone, set `INVITE_REQUIRED=false` (`GROUP_HOST_INVITE_REQUIRED=false` in compose).
- `GROUP_FOUNDERS` (`GROUP_HOST_FOUNDERS` in compose) is gone. Run `atgrp admin founder add <did>` for each DID it named.

### Fixes

#### Moving an account here shows its whole address

The console's page for moving an account here showed only the first part of the account's address here, which read as if something were missing. It now shows the domain after the field, as starting a group does, and puts Cancel the move beside Copy it here and Finish moving it, rather than under them.

#### Moving an account here says to back it up first

The console's page for moving an account here now says to back the account up before moving it, as a move that stops partway can leave it hard to get back, and links to PDS MOOver, which backs up an account's records and files (not yet its spaces) and says more on moving an account safely.

#### Moving an account here stops rather than leave behind a file it has

Moving an account here, from the console or with `atgrp account import`, went on without a file its server failed to send, so the account could move without some of its pictures and videos. Now a file that doesn't come stops the move before its server is asked for the code, saying how many files did not come: `UpstreamFailure` when its server failed to send one, so it can be started again, and `BlobTooLarge` for one larger than the host keeps. A file its server lists but no longer has, or sends as something else, is still left out, as it is lost there already.

## 0.9.0 (2026-12-02)

### Features

#### XRPC refusals answered as atproto's reference server answers them, and lexicons resolved over DNS

The host answers its XRPC refusals through the shared `atproto-server` crate. A call to an `org.atgrp.*` method is checked against its lexicon as the reference server checks one: asked with the wrong HTTP method, it is refused `InvalidRequest` (it was a 405); a JSON input over 2 MiB is `PayloadTooLargeError` (it was `PayloadTooLarge`); and a value the lexicon refuses is said the reference's way (`Input/roles/2/role must not be longer than 64 bytes`). A method that takes no input, `cancelAccountMove`, refuses a body (`A request body was provided when none was expected`), as the reference does; the console sends it none. A failure of the host's own is `InternalServerError` saying only `Internal Server Error`, its cause in the host's log alone, and a method the host has no answer for is `MethodNotImplemented` saying `Method Not Implemented`.

Another app's permission set is resolved as atproto publishes lexicons: its `_lexicon` TXT record is asked of the DNS servers `DNS_SERVERS` names (`1.1.1.1:53,8.8.8.8:53` unless set), and its record read from its publisher's repo as `com.atproto.sync.getRecord` proves it. `DNS_OVER_HTTPS` is gone: a host that set it sets `DNS_SERVERS` instead.

#### `com.atproto.sync.getRepoStatus` answered for the groups the host holds

The host answers `com.atproto.sync.getRepoStatus` as a PDS does: an active group with `active: true` and its `rev`, a switched-off one with `active: false` and `status: deactivated`, and a deleted one, gone from the host, with `RepoNotFound`. An app can now tell when a group's account is deleted.

### Fixes

#### `atgrp invite send --undo` with no invite waiting, and `rule set --rule` with no rule's key, say so

`atgrp invite send --undo` with no invite to the person waiting says there is no invite to undo, rather than asking the host to delete one with no key and reporting its `InviteNotFound`. `atgrp rule set --rule <key>` (and the `rule_set` and `rule_delete` tools) take an existing rule's key, a TID, as the usage now says, and refuse anything else before asking the host.

#### Built on atproto 0.7.0, atproto-client 0.12.0 and atproto-server 0.4.0; a moved account's unreadable space entries are left behind

The host and `atgrp` build on the new release. Moving an account here, in the console or with `atgrp account import`, reads its spaces and files through atproto-client's `space::Account`: each file is checked against its CID, and a space or file its server lists that cannot be read is left behind, logged by the host and printed by `atgrp` as a `left` line, rather than asked for. In the console, a space whose meta its server will not export fails the move with the server's own refusal rather than "exported nothing". A procedure an MCP tool asks of the host is read without a stated length, as one sent over HTTP/2 is.

#### Every route answers any origin

A browser app signed in as a group can read its repo through the host, as from any PDS. `describeServer`, `describeRepo`, `getRecord`, `listRecords`, `resolveHandle`, the `sync` methods and the `org.atgrp.*` methods now answer any origin and their preflights, where before only the OAuth routes, the methods an app calls with a token, and a space's reads did. A refusal before a method's handler, such as a parameter its lexicon doesn't take, is readable from a page too. A preflight allows whichever headers it asks to send.

#### Moving an account brings its large files, however slowly its server sends them

Moving an account here, or a group from another host, copied each file and repo with the 10 seconds the host gives any call to another server, so a video of tens of MB from a server sending a few MB a second was cut off and left behind. Files and repos copied, and a group's files read from its writers' servers, are now waited on for up to 10 minutes while they keep coming, and given up on only once their server is silent for 10 seconds.

#### Spaces, repos and syncers reached through atproto-client

The host reads its groups' spaces at their writers' PDSes, copies an account's or a group's repo and files when it moves here, and tells syncers, PDSes and relays what changed, through the shared `atproto-client` crate's space, sync and XRPC clients. A repo is asked for as STAR-lite, zstd'd, where its host serves one, and a CAR otherwise. A syncer confirming its registration must answer with a success, and a failure to read another server now names the method and the error it answered (`getRepo: RepoNotFound (404): …`).

#### Groups' handles can get certificates on demand

`/tls/ask` answers 200 for the address of a group that's on, such as `hikers.groups.example.com`, as well as for a group's own domain. So a proxy in front can get each handle's certificate the first time someone asks for it, with no wildcard certificate and no DNS credentials. Any other name under the handle domain, and the address of a switched-off group, still gets 404. `docs/deploying.md` shows the Caddyfile for it, and how to run the proxy on the machine itself rather than in docker.

## 0.8.0 (2026-11-30)

### Features

#### Choose to see the console light or dark

The menu under your handle has Appearance: System, Light or Dark. A choice takes effect at once, is kept in a cookie of the console's own for a year, and every page is drawn in it from its first byte. System, as before, follows the device.

#### Approving an app is a page of its own, over the host's background

The page an app's request is approved on is one card, without the console's header and footer: at its top, the host's name and logo and who is signed in, whose menu switches account, adds one or signs out. With one group to approve, Decline sits beside its button. "Technical details" and the operator's links are at the card's foot. `BACKGROUND_LIGHT_URL` and `BACKGROUND_DARK_URL` set the picture behind the card, served at `/img/background-light` and `/img/background-dark`, and `getBrand` names them as `backgrounds`.

#### A host's operator names it, and gives it a logo and links to their pages

`SERVICE_NAME`, `LOGO_URL`, `HOME_URL`, `PRIVACY_POLICY_URL`, `TERMS_OF_SERVICE_URL`, `SUPPORT_URL` and `CONTACT_EMAIL` say how the host shows itself. The console draws the name and logo in its header and its pages' titles, and links the operator's pages from its footer, reading them from the host by `org.atgrp.internal.getBrand`. The host serves its logo at `/img/host`, read as an app's logo is: only a PNG, JPEG, GIF or WebP image of at most 256 KiB. `describeServer` gives the privacy policy and terms of service as its `links`, and the email address as its `contact`. Unset, the console is Atmosphere Groups as before.

#### A host's operator sets the colour that acts, and the console's palette

`PRIMARY_COLOR` and `PRIMARY_COLOR_DARK`, each `#rgb` or `#rrggbb`, make the console's buttons, links and marks the operator's colour, with their hover, wash and link line mixed from it and the text on a button whichever of white or the page's ink reads better. Without a dark one, the light one is lifted lighter. `PALETTE` sets the rest of the console, its paper, cards, lines and ink: `paper`, its own warm one, or a gray faintly tinted to go with a primary colour, `slate` (blue), `neutral` (none), `sage` (green) or `mauve` (purple). `getBrand` answers them as `colors` and `palette`; the host refuses to start on any other colour or palette. In dark, the quietest text reads more clearly on the console's wells.

## 0.7.0 (2026-11-30)

### Features

#### Identities, guarded requests and service tokens by atproto-client

The host resolves identities, asks the hosts others' data names, and checks a space's delegation tokens and a group's token for moving here with the `atproto-client` crate. Its requests to such hosts now share one pool of connections rather than a client each. Whose a handle is, it keeps five minutes as it keeps DID documents, but asks again to check a group's own domain or an account moving here. `HANDLE_RESOLVERS` names a handle's own `/.well-known/atproto-did` as `well-known`, asked over the scheme `DID_WEB_SCHEME` says, where it was `well-known:<scheme>`: the host refuses to start with the old form. With `DID_WEB_SCHEME=http`, as on a test network, a handle may be any name, as `127.0.0.1:2584`. `atgrp` calls hosts and its own PDS through the same crate.

Each call the host makes to resolve an identity or check a token is logged as a `call` line, attempt by attempt, in the trace of the request it is made for, and sends a `traceparent` naming that trace; a refusal it is answered with is logged as `refused`.

#### The console signs people in with atproto-client's OAuth client

Signing in to the console, signing up, and signing in to an account to move here go through `atproto-client`'s OAuth client, which holds an authorization server to atproto's profile: it must require PAR, take client metadata documents, say who answers (`iss`, which a callback must carry), and list the methods the profile asks. Before the tokens are taken, at the callback and before each refresh of a move's session, the account's authorization server is read again from its DID and must be the one that issued them. A sign-in refused after its code was redeemed, as another account's, has its grant revoked. What a sign-in gives back is its refresh token, which ends the whole grant, where it was the access token.

The console's client metadata is a confidential web client's as atproto's profile has it, with a second redirect, `/console/move/callback`, for an account being moved here; it answers 500, saying why, where `CONSOLE_URL` is not https at a public name, as no authorization server takes such a client. A sign-in waiting for the browser is kept in the database whole, and a move keeps its account's session there by the account; a move under way when the host is upgraded is let go, to be signed in to again. An account's server is read at most 16 MiB an answer, and 256 MiB a repo or file, while it moves.

Each call the host makes to a host others' data names (sending a call on, telling a PDS or a syncer, reading a client's metadata, a group's own domain) is now logged as a `call` line and sends a `traceparent`, as identity calls were.

#### An app keeps reading a space the group makes after approving it

Approval now keeps a scope that only reads spaces of a type (`space:T?action=read`), or of a type and key, where the group has no such space yet. Before, it was withheld, and a grant keeps its scope through every refresh, so an app approved before the group made the space could never read it without being approved again. Each credential still asks whether the member reads the space at that moment, so the scope reads nothing the member doesn't. A scope that writes, or reads a space the group already has that the roles don't read, is withheld as before. Grants already made keep the scope they were given: an app reads a space made since only once a member approves it again.

### Fixes

#### The console signs in with one OAuth client, and checks service auth by atproto-client

The console signs people in, and signs in to accounts being moved here, with one OAuth client on atproto-client 0.6. A sign-in coming back to the other one's callback (the console's at a move's, or a move's at the console's) is refused as one this browser did not start, approved or not. A move finished or cancelled while its account's session was being refreshed stays ended: the refreshed tokens are given back, and the move answers `NotFound`.

Service auth sent to the host's own methods, to `notifyRepoUpdate` and `notifyCredentialsRevoked`, and an account's token for moving here, are checked with atproto-client's `verify_any`, for the audiences each took before. A token's audience and method are now checked before any key is read: `notifyRepoUpdate` checks its `space` is well formed first, and a token for an account not hosted here is refused by `notifyCredentialsRevoked` before its signature.
An account's token for moving here whose DID can't be resolved is refused `InvalidToken`, as one whose DID names no key is, where it was `InvalidRequest`.

#### A list's last page names no cursor

The last page of a list names no `cursor`, where it named `"cursor": null`, which a lexicon's `cursor`, a string, does not allow, so a client checking answers against the lexicons (as `@atproto/lex` does) refused it. That was `com.atproto.repo.listRecords`, `com.atproto.sync.listRepos` and `listBlobs`, `com.atproto.space.listRecords`, `listRepoOps` and `listBlobs`, `org.atgrp.listJoinRequests`, `org.atgrp.internal.listInvites` and `org.atgrp.internal.listSpaceRecords`.

#### Moving a group and revoking a token name their errors

The lexicons of `org.atgrp.internal.migratePrepare`, `migrateReceive`, `migrateComplete`, `migrateActivate` and `revokeGroupToken` now list the errors each answers beyond those any method may, with when, so a client can tell one refusal from another by its name: `NotController`, `NotAllowed`, `AlreadyHere`, `BadServiceJwt`, `HandleNotAvailable`, `SourceUnreadable`, `InvalidOperation`, `NotYet` and `NotFound`.

#### Scopes read as atproto's reference reads them

The host reads OAuth scopes, roles' permissions and space policies' permissions with atproto 0.4.4's `scope` module, as atproto's permission spec and `@atproto/oauth-scopes` read them. A scope its grammar doesn't take is no scope: one naming an action there is none of (`repo:C?action=upsert`, where the unknown action was left out before), a parameter its resource doesn't take, a value it takes once named twice, a collection that isn't an NSID, or an `rpc:` audience with no `#service`. Approval withholds such a scope, and `createSpace` and `updateSpace` refuse a policy permission that is one (`InvalidRequest`).

A blob scope names one type or pattern: `blob:image/*,video/*` is no scope, where it was read as both. An upload's type is compared with the scope as written, not ignoring case, so `IMAGE/png` no longer passes `blob:image/*`. A token now keeps each blob scope it is given as one scope per type, lowercase (`blob?accept=Image/PNG` becomes `blob:image/png`).

An `rpc:` scope for one of the host's own methods names it at `<host DID>#atgrp` or `*`; the host's DID alone, which it took before, is no audience. `space?spaceType=T` is now kept at approval as `space:T` is.

Tokens already issued keep what they were granted: upgrading rewrites each grant's scope once so that it reads the same. A blob list becomes a scope per type, lowercase; unknown actions and parameters, and repeated values after the first, are dropped; and the host's DID alone as an audience of its own methods becomes `<host DID>#atgrp`. A scope that granted nothing before still does. Roles and space policies already written are records and are not rewritten: a permission in one that the grammar doesn't take now grants nothing. Those the console and `atgrp` write all read the same.

#### Service auth is checked with atproto-client 0.7.1's `verify_with`

The host's service auth and an account's token for moving here are checked with atproto-client 0.7.1's `verify_with`, which judges a token's audience itself, and tells an issuer that can't be resolved from one naming no key. An account's token for moving here whose DID can't be resolved is refused `InvalidRequest` again, as before 0.6; one whose DID names no key, or whose signature doesn't hold, is still `InvalidToken`.

## 0.6.1 (2026-11-27)

### Fixes

#### DPoP proofs, PKCE, did:webs and AT URIs are read by atproto 0.4.1

The host checks DPoP proofs, PKCE verifiers and challenges, `did:web`s and AT URIs with the `atproto` crate's own, as the reference implementation does. A DPoP proof with an `ath` sent with no access token, as to `/oauth/par` or `/oauth/token`, is now refused (`invalid_dpop_proof`), where before its `ath` went unread. A pushed authorization request whose `code_challenge` is not 43 to 128 unreserved characters is refused there, rather than at the token endpoint. A `PUBLIC_URL` whose host is no hostname, with a port if any, is refused at start unless `SERVICE_DID` is set, and `atgrp` refuses an `ATGRP_HOST` or `--to` address whose did:web it cannot make, unless `ATGRP_HOST_DID` or `--to-did` names one.

#### The console's header stays on one line on a phone

The site's name and the signed-in account's menu sit side by side at every width. On a narrow screen the handle in the menu is cut short with an ellipsis, rather than the menu dropping to a second line under the name.

#### The host asks no host a DID or handle names at a private address

A `did:web`'s document, a handle's `/.well-known/atproto-did`, the PDS a DID document names (told of a write in a space or of revoked credentials, or read for a space's repo or file) and a group's own domain, when the host checks that it reaches it, are now asked only over `https`, at public addresses, with no redirect followed. These are the rules the host already held client metadata, syncer endpoints and proxied services to. Before, anyone controlling a `did:web` or a handle could point the host at an address on its own network. A host whose `PUBLIC_URL` is `http`, a network of test servers, asks them over `http` too, at any address, as before. So `DID_WEB_SCHEME=http` now reaches a `did:web`'s own host only from such a host. The addresses `DID_WEB_HOSTS` sets are the host's own settings, and are read as they are set.

## 0.6.0 (2026-11-27)

### Features

#### The Apps page names apps as they name themselves, and says what was done in words

The apps acting as a group are listed by the name and icon their client metadata gives (`client_name`, `logo_uri`), with the domain of their client ID beside the name, what their scope lets them do ("Can post and make changes as the group", or "Can read the group's profile and members, and see requests to join" for an app that only reads), and who approved them. The app's icon shows on the approval page too, where an app asks to sign in as a group. The host reads the icon itself and serves it at `/img/app?id=<client ID>`: only an `https` `logo_uri` on the client ID's own origin, a PNG, JPEG, GIF or WebP by its bytes, 256 KiB at most, kept ten minutes. An app with none is drawn as its initial.

The card under them is now "Changes made as the group", made by apps and by members in the console, each said as it is seen: "@alice.test made the group members-only", "Grain (grain.social) created the group's Grain profile". A change to a space names it by what the group keeps there (its profile, its members, its pool), never by its URI, and a change to who may read it says so. Another app's record is named by its app and kind, with its lexicon's description under it where the host can resolve the lexicon. `org.atgrp.internal.listGroupTokens` gives what these are said from: each app's `client`, a space change's `space`, and a write's `description`.

## 0.5.1 (2026-11-27)

### Fixes

#### A group's record is served with its proof

The host answers `com.atproto.sync.getRecord`, as a PDS does: a CAR rooted at the group's signed commit, holding the tree's nodes down to the record and the record itself, or proving it absent. Apps that read a record a group just wrote through `getRecord` were refused with `MethodNotImplemented`, so the record showed only once the network brought it.

## 0.5.0 (2026-11-27)

### Features

#### An app signed in as a group calls other services through the host

An app signed in as a group (with OAuth or an app password) calls other services as the group the way it would through any account's PDS: a call with `atproto-proxy: <did>#<service>` to a method the host doesn't serve is sent on to that service with service auth the group signs (`aud` the service's DID, `lxm` the method, a minute), and its answer streamed back. `com.atproto.server.getServiceAuth` gives an app such a token to send itself. A token's scope must hold the call (`rpc:<method>?aud=<did>#<service>`, a permission set that gives it, or `transition:generic`), or it fails `ScopeMissingError`, and its member must still hold `repo:*`. An app password's session calls anything but chat unless it may use chat. The host refuses methods that manage an account directly, itself as the service, and services not at a public address.

Signing an app in now keeps `transition:generic` and `transition:chat.bsky` for members holding `repo:*`, and other apps' permission sets (`include:social.grain.authFull?aud=…`) as far as the member's roles grant their parts. A set is read as its app publishes it: its `_lexicon` TXT record, read from `DNS_OVER_HTTPS` (Cloudflare's unless set), names the repo holding it.

## 0.4.1 (2026-11-27)

### Fixes

#### The relays are asked to read the host as it starts

The host asks each relay in `PDS_CRAWLERS` to read its firehose (`com.atproto.sync.requestCrawl`) as it starts, before it writes anything, and every 20 minutes after, whether or not it wrote anything. It asked only after writing an event, which a relay reading the host for the first time never received, so a new host's first group could miss the relays entirely. It logs `asked the relay to crawl` or `requestCrawl failed` for each relay each time.

## 0.4.0 (2026-11-26)

### Breaking Changes

#### The host follows the Atmosphere Groups spec as released

The host now follows the Atmosphere Groups spec (tangled.org/atmospheregroups.org/spec) as it was released. Groups made before this change keep their old records, which the host no longer reads.

- A group's profile is now two records in its meta space: `org.atgrp.about` (display name, description, avatar and `website`, which was `url`) and `org.atgrp.config` (its join policy). The banner is gone. A group's rules and labeler moved to its members space. Its declaration is empty.
- Records and spaces were renamed: `acceptance` is now `confirmation`, and the `invites` inbox space is now `inbox`. In roles and space policies, `scopes` is now `permissions`, and in roles, `assignable` is now `canAssign`. A role's ID is lowercase letters and `-`, at least three of them.
- The permission sets are now `authManageBasic`, `authManageMembers`, `authModerate` and `authManageAdmin`. `authModerate` no longer admits, invites or assigns roles.
- Moderation methods are now under `org.atgrp.mod.*`: `submitReport`, `querySubjects`, `querySubjectHistory` and `updateSubject`. A subject is either open or resolved. Moderators tag subjects instead of escalating them, and can reopen a resolved one. Report reasons are `org.atgrp.mod.defs#reason*` tokens. Appeals go through the new `mod.submitAppeal`, and an account reads its own history with `mod.querySelfHistory`.
- An app signed in as the group no longer passes `group` to the group methods.
- `requestJoin` now returns the caller's existing request or membership, where before it refused them.
- `atgrp`: `role set` and `role grant` now take `--permissions` and `--can-assign`, `profile set` takes `--website`, `mod list` filters by tags and sorts, and `mod update` replaces `mod resolve`.

### Features

#### Space URIs are at:space/

The host names a space `at:space/<authority>/<type>/<skey>`, and a record in one `at:space/<authority>/<type>/<skey>/<repo>/<collection>/<rkey>`, as the spaces alpha of November 24, 2026 does (@atproto/space 0.0.0-spaces-alpha-20261124235736). They were `at://<authority>/space/…`. Every method, the console, `atgrp` and the MCP tools answer and take the new form; a space or a record in one named the old way is refused, as anything that is not one is. The host renames the spaces its database keeps, and the moderation subjects and events that name them, when it starts.

#### An app signed in as a group reads its spaces

`com.atproto.space.getDelegationToken` answers an app signed in as a group, as a PDS answers one signed in as its account: a delegation token the group signs for one of its spaces, which buys a credential from `com.atproto.space.authorizeSpaceSync` to read the space, with `notify` if the app wants to hear of its changes. The session's scope must read the space (`space:<type>?action=read`, `ScopeMissing` otherwise), and the member who approved it must read it at that moment (`NotAuthorized`). So an app an admin approves once reads a group's `meta`, `members` and its own spaces, the members' records in them at their PDSes included, the Atmosphere Groups proposal's shared application session. Before, a group session could write in its spaces and read none of them.

#### An app signed in as a group calls its methods with rpc: scopes, and what its grant bought ends with it

Approval keeps `rpc:org.atgrp.listJoinRequests`, `denyJoinRequest`, `listModSubjects`, `getModSubjectHistory` and `resolveModSubject` (for this host or `aud=*`) when the approving member's roles hold the action each asks (`admit`, `mod.read`, `mod.resolve`). Those methods then answer the group session's DPoP token as well as a member's service auth, asking the member's roles again at each call (`Forbidden`), and the scope (`ScopeMissing`).

The delegation tokens a group session is given, and the space credentials and `notify` registrations they buy, are kept with its grant. When the grant ends (`revokeGroupToken`, `/oauth/revoke`, `deleteSession`, its member put out), or its member reads a space no more after a members-space write or a policy change, its credentials there are revoked, the writers' PDSes told, its registrations withdrawn, and its unspent delegations buy nothing.

#### /oauth/token names the approving member

A token response, to a code or a refresh, carries `member`, the DID of the member who approved the grant: this host's own field, beside `sub`, the group.

### Fixes

#### LastConfigurer says what to do, in words a person reads

`leaveGroup`, refused because nobody else could run the group, says "You're the group's only admin. Make someone else an admin first." A write to the members space that would leave nobody running it says "That would leave the group with no admin. Make someone else an admin first." `leaveGroup`'s lexicon describes `LastConfigurer` in the same words, so an app can show it to the person.

## 0.3.0 (2026-11-25)

### Features

#### The project is Atmosphere Groups

The lexicons are `org.atgrp.*`, and the host's own methods `org.atgrp.internal.*`; they were `fyi.opensocial.*`.

The command is `atgrp`, and reads `ATGRP_AS`, `ATGRP_PASSWORD`, `ATGRP_HOST`, `ATGRP_HOST_DID`, `ATGRP_SEED_INVITE` and `ATGRP_IMPORT_PASSWORD`. `just atgrp` runs it.

The host's DID document names its service `#atgrp`, of type `AtgrpGroupHost`, so an app proxies to `<did>#atgrp`.

The project is Atmosphere Groups, implementing the Atmosphere Groups proposal.

#### The host's own methods are internal, and groups no longer have websites

The methods that are this host's own, not the Atmosphere Groups proposal's, moved to `org.atgrp.internal.*`, with the views they answer in `org.atgrp.internal.defs`. A caller names them by their new NSIDs.

A group's website is gone: `putSite`, `deleteSite`, the `fyi.opensocial.site` record, the `fyi.opensocial.siteSpace` space type, the site kit and the page the host served around a site, `opensocial site` and the `site_publish` and `site_delete` MCP tools. A group's address now only redirects, to its own domain or to its page in the console.

A group's own domain stays, as `org.atgrp.internal.putGroupDomain` and `deleteGroupDomain`, `atgrp group domain` and the `group_domain` MCP tool, and the group's view names it as `domain`. `SITE_CHECK_AT` is now `DOMAIN_CHECK_AT`, and the host no longer reads `SITE_SHELL_DIR`, `SITE_HANDLE_RESOLVER` or `SITE_PLC_URL`.

`@opensocial/sdk` is gone.

### Fixes

#### A space read's signature and audience are refused as the reference refuses them

A space credential's request whose HTTP Message Signature fails, or whose `Atproto-Space-Audience` is missing or not a DID, is refused with 401 `BadSpaceSignature`, the spaces alpha's name, where it was `BadSignature`. A request signed for another repo than the one it reads is refused with 401 `BadSpaceAudience`, where it was 400, and only once its signature holds.

#### A space credential for another space is refused as InvalidCredential

A space read or an authority's method called with a sound space credential for another space is refused with 400 `InvalidCredential`, as the spaces alpha's reference refuses it, where it was 401 `BadJwtSub`. It is checked last, after the request's signature, revocation and audience, and a credential is looked up as revoked under the space it was issued for.

## 0.2.0 (2026-11-24)

### Features

#### A group's profile has the opensocial proposal's fields alone

`fyi.opensocial.profile` now holds what the proposal's `group.opensocial.profile` does: `displayName`, `description`, `avatar`, `banner`, `joinPolicy` and `url`, with `createdAt` beside them. `location`, `online`, `topics`, `languages` and `links` are gone, from the profile and from `getGroup`, with the `community.lexicon.location` lexicons. The console's profile settings no longer ask where a group meets, what it's about, its languages or its links, and its card no longer shows them. `opensocial profile set` and the `profile_set` MCP tool no longer take those fields, and nothing asks a favicon service for a link's icon, so the host, the console and the command no longer read `FAVICONS`. A profile written with the old fields keeps them in its record, but they aren't shown, and the console drops them when it next saves the profile.
