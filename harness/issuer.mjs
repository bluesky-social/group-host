// An app that vouches for people to a host, as Grain does: its did:web's
// document, served, naming its atproto signing key (a P-256 key, as
// `#atproto`), and the admissions it signs with that key, each a short
// JWT naming the person, for the host's `redeemAdmission`. A world's host
// takes its word (FOUNDER_ISSUERS, ./world.mjs), and reads its document
// where it is served (DID_WEB_HOSTS).

import { createPrivateKey, generateKeyPairSync, randomBytes, sign } from 'node:crypto';
import { createServer } from 'node:http';

/// P-256's order: a signature's `s` above half of it is written as `n - s`,
/// the low-S form atproto's verifiers take.
const N = 0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551n;

const BASE58 = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';

/// `bytes` in base58btc, as a multibase writes it after its `z`.
function base58(bytes) {
  let n = BigInt(`0x${Buffer.from(bytes).toString('hex') || '0'}`);
  let out = '';
  while (n > 0n) {
    out = BASE58[Number(n % 58n)] + out;
    n /= 58n;
  }
  for (const b of bytes) {
    if (b !== 0) break;
    out = `1${out}`;
  }
  return out;
}

/// The public half of `jwk`, a P-256 key, as a DID document's Multikey
/// names it: its multicodec (p256-pub, 0x1200) and the point, compressed.
function multikey(jwk) {
  const x = Buffer.from(jwk.x, 'base64url');
  const y = Buffer.from(jwk.y, 'base64url');
  const point = Buffer.concat([Buffer.from([y.at(-1) % 2 ? 3 : 2]), x]);
  return `z${base58(Buffer.concat([Buffer.from([0x80, 0x24]), point]))}`;
}

/// The issuer `did:web:<name>`, its document served at a port of its own,
/// `at`: its `did`, its private `key` (a JWK, for `admission`), and `close`.
export async function serveIssuer(name = 'grain.test') {
  const { privateKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' });
  const key = privateKey.export({ format: 'jwk' });
  const server = createServer((req, res) => {
    if (req.url !== '/.well-known/did.json') return res.writeHead(404).end();
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(document));
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const did = `did:web:${name}`;
  const at = `127.0.0.1:${server.address().port}`;
  const document = {
    '@context': ['https://www.w3.org/ns/did/v1', 'https://w3id.org/security/multikey/v1'],
    id: did,
    verificationMethod: [
      { id: `${did}#atproto`, type: 'Multikey', controller: did, publicKeyMultibase: multikey(key) }
    ]
  };
  return { did, at, key, close: () => server.close() };
}

/// An admission from `issuer` ({did, key}, as `serveIssuer` made it) for
/// the person `sub` to the host `aud`, good for ten minutes; `expired`,
/// one whose ten minutes are over.
export function admission({ did, key }, { aud, sub, expired = false }) {
  const iat = Math.floor(Date.now() / 1000) - (expired ? 1200 : 0);
  const part = (it) => Buffer.from(JSON.stringify(it)).toString('base64url');
  const input = `${part({ typ: 'JWT', alg: 'ES256' })}.${part({
    iss: did,
    aud,
    sub,
    lxm: 'org.atgrp.internal.redeemAdmission',
    iat,
    exp: iat + 600,
    jti: randomBytes(16).toString('hex')
  })}`;
  const sig = sign('sha256', Buffer.from(input), {
    key: createPrivateKey({ key, format: 'jwk' }),
    dsaEncoding: 'ieee-p1363'
  });
  const s = BigInt(`0x${sig.subarray(32).toString('hex')}`);
  if (s > N / 2n) Buffer.from((N - s).toString(16).padStart(64, '0'), 'hex').copy(sig, 32);
  return `${input}.${sig.toString('base64url')}`;
}
