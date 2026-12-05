---
default: patch
---

# Space delegation tokens and notifications are checked as the reference checks them

`authorizeSpaceSync` spends a delegation token the moment it verifies, so one refused afterwards (for another space, a space never made, or a reader the space doesn't let in) can't be traded again. It no longer reads a token's `iat`, and takes one whose `exp` is up to an hour ahead. An empty `delegationToken` or `clientAttestation` is as none, either one given as anything but a string is `InvalidRequest`, and so is a `credentialKey` written uncompressed. The credentials and tokens the host signs carry a 32-digit `jti`.

`notifyRepoUpdate` and `notifyCredentialsRevoked` refuse a token from a service of the account (`did#fragment`) rather than the account itself, and an OAuth token, refresh token or DPoP proof (`BadJwtType`). Service auth everywhere answers the reference's error names: `MissingJwt`, `JwtExpired`, `BadJwtSignature`, `AuthenticationRequired` for a signer whose key can't be read, and 400 `InvalidToken` for an `Authorization` header that isn't two words or names an unknown scheme. A space credential sent so is refused the same way, and one signed by no DID is `BadJwt`.
