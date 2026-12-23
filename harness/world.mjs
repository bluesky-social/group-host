// A world to use the console in: the reference PDS and PLC
// (harness/pds.mjs), the host over them, the console's build in front of
// the host, and a group of alice's, made with service auth from her PDS, as
// a member's own client would. The e2e flows run over one
// (e2e/setup.mjs), and `just look` over another (look/look.mjs), each
// behind the https front here (`tlsFront`); `just dev` runs one for a
// person to look at (dev.mjs), behind portless.

import { serveDomains } from './domains.mjs';
import { serveIssuer } from './issuer.mjs';
import { serveApps } from './oauth-app.mjs';
import { spawn } from 'node:child_process';
import { mkdtempSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

export const root = resolve(fileURLToPath(new URL('.', import.meta.url)), '..');

/// The first line `child` prints that `wanted` takes.
export const line = async (child, wanted) => {
  for await (const l of createInterface({ input: child.stdout })) if (wanted(l)) return l;
  throw new Error(`${child.spawnfile} stopped before it was ready`);
};

/// A port nothing listens on now.
export const free = () =>
  new Promise((done) => {
    const server = createServer().listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => done(port));
    });
  });

/// Until `url` answers, for up to a minute: a dev server on a busy machine
/// can take far longer than usual to start.
const up = async (url) => {
  for (let i = 0; i < 600; i++) {
    if (
      await fetch(url).then(
        () => true,
        () => false
      )
    )
      return;
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`${url} never answered`);
};

/// The console's front for a browser the harness drives, harness/tls-proxy.mjs
/// with the certificate the PDS trusts, for the name only it resolves
/// (harness/pds.mjs), which the browser is told (`resolving`).
export const tlsFront = async (consolePort, net, children) => {
  const args = [join(root, 'harness/tls-proxy.mjs'), net.console.cert, net.console.key];
  const proxy = spawn('node', [...args, String(consolePort)], {
    stdio: ['pipe', 'pipe', 'inherit']
  });
  children.push(proxy);
  const port = (await line(proxy, (l) => /^\d+$/.test(l.trim()))).trim();
  return `https://${net.console.host}:${port}`;
};

/// Chromium's argument that sends the console's name, and every name
/// beside it, to this machine.
export const resolving = '--host-resolver-rules=MAP *.group-host.internal 127.0.0.1';

/// `account`'s service auth for `aud` and `lxm`, from their own PDS.
export const serviceAuth = async (pds, account, aud, lxm) => {
  const session = await fetch(`${pds}/xrpc/com.atproto.server.createSession`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ identifier: account.handle, password: account.password })
  }).then((r) => r.json());
  const asked = `${pds}/xrpc/com.atproto.server.getServiceAuth?aud=${encodeURIComponent(aud)}&lxm=${lxm}`;
  const { token } = await fetch(asked, {
    headers: { authorization: `Bearer ${session.accessJwt}` }
  }).then((r) => r.json());
  return token;
};

/// Starts a world with `accounts` on the reference PDS, its console
/// served at the port `front` is given and reached at the https address
/// `front` answers with (`front(consolePort, net, children)`): built, or
/// with `live`, by the dev server, redrawn as its source changes, from
/// `web`, this checkout's unless another is given. `pdsEnv`
/// is the PDS's environment beyond this one's; `handleDomain`, the domain
/// its groups' handles and addresses are under. Its host starts groups for
/// anyone, unless `invites`: then only for its founders, as a host does by
/// default. dan is its operator (HOST_ADMINS), so a founder; alice is not
/// one, though Riders is hers all the same. An app it takes the word of
/// (FOUNDER_ISSUERS, ./issuer.mjs) signs admissions: `issuer`, to sign
/// them with. What domains of groups' own do is said at `domains`
/// (./domains.mjs). Its parts, and `stop`.
export async function start({
  accounts,
  front,
  pdsEnv = {},
  live = false,
  handleDomain = '.groups.test',
  invites = false,
  web = join(root, 'web')
}) {
  const children = [];
  const stop = () => children.reverse().forEach((c) => c.kill('SIGTERM'));
  try {
    const pds = spawn('node', [join(root, 'harness/pds.mjs'), '--accounts', accounts.join(',')], {
      stdio: ['pipe', 'pipe', 'inherit'],
      env: { ...process.env, ...pdsEnv }
    });
    children.push(pds);
    const net = JSON.parse(await line(pds, (l) => l.startsWith('{"pds"')));
    const account = (name) => {
      const it = net.accounts.find((a) => a.handle === `${name}.test`);
      if (!it) throw new Error(`${name}.test is not one of this world's accounts`);
      return it;
    };
    const operator = invites ? account('dan') : null;

    const [hostPort, consolePort] = [await free(), await free()];
    const base = await front(consolePort, net, children);
    const host = `http://localhost:${hostPort}`;
    const did = `did:web:localhost%3A${hostPort}`;
    // Apps on the web to sign in as a group (oauth-app.mjs), and the
    // host's DNS-over-HTTPS, which resolves no other app's lexicon here.
    const apps = await serveApps(host);
    children.push({ kill: apps.close });
    const issuer = await serveIssuer();
    children.push({ kill: issuer.close });
    const domains = await serveDomains(did);
    children.push({ kill: domains.close });

    const server = spawn(join(root, 'target/debug/group-host'), [], {
      stdio: ['ignore', 'pipe', 'inherit'],
      env: {
        ...process.env,
        PORT: String(hostPort),
        PUBLIC_URL: host,
        CONSOLE_URL: base,
        DATA_DIR: mkdtempSync(join(tmpdir(), 'group-host-world-')),
        PLC_URL: net.plc,
        DID_WEB_SCHEME: 'http',
        HANDLE_DOMAIN: handleDomain,
        // A domain said to name a group, before any the PDS knows.
        HANDLE_RESOLVERS: `${domains.at},${net.pds}`,
        DOMAIN_CHECK_AT: domains.at,
        // No lexicon of another app's resolves: nothing answers there.
        DNS_SERVERS: '127.0.0.1:1',
        // Every browser, page and command here is one address, asking far
        // more than any one person would.
        RATE_LIMITS: 'off',
        // Anyone starts groups, as every flow and guide has them do, but
        // in a world made to show the invite code it asks for.
        INVITE_REQUIRED: String(invites),
        FOUNDER_ISSUERS: issuer.did,
        DID_WEB_HOSTS: `${issuer.did.slice('did:web:'.length)}=${issuer.at}`,
        ...(operator && { HOST_ADMINS: operator.did })
      }
    });
    children.push(server);
    await line(server, (l) => l.startsWith('listening on'));

    const serve = live
      ? [
          'npx',
          ['vite', 'dev', '--port', String(consolePort), '--strictPort', '--host', '127.0.0.1']
        ]
      : ['node', ['build']];
    const served = spawn(serve[0], serve[1], {
      cwd: web,
      stdio: ['ignore', 'inherit', 'inherit'],
      // A body as large as the host takes, past the Node adapter's 512K.
      env: {
        ...process.env,
        PORT: String(consolePort),
        HOST: '127.0.0.1',
        GROUP_HOST: `http://127.0.0.1:${hostPort}`,
        ORIGIN: base,
        BODY_SIZE_LIMIT: '64M'
      }
    });
    children.push(served);
    await up(`http://127.0.0.1:${consolePort}/`);

    /// `lxm` done as `who`, with service auth from their PDS: its answer.
    const call = async (who, lxm, input) => {
      const res = await fetch(`${host}/xrpc/${lxm}`, {
        method: 'POST',
        headers: {
          'content-type': 'application/json',
          authorization: `Bearer ${await serviceAuth(net.pds, who, did, lxm)}`
        },
        body: JSON.stringify(input)
      });
      if (!res.ok) throw new Error(`${lxm.split('.').at(-1)}: ${await res.text()}`);
      return res.json();
    };

    // A group of alice's, as her own client would make one: on a host
    // that asks for invites, its operator letting her in for it, then not.
    const alice = account('alice');
    if (operator) await call(operator, 'org.atgrp.internal.addFounder', { did: alice.did });
    const riders = await call(alice, 'org.atgrp.internal.createGroup', {
      handle: `riders${handleDomain}`,
      displayName: 'Riders'
    });
    if (operator) await call(operator, 'org.atgrp.internal.removeFounder', { did: alice.did });

    return {
      base,
      host,
      did,
      net,
      riders: riders.did,
      apps: apps.origin,
      issuer: { did: issuer.did, key: issuer.key },
      domains: domains.at,
      stop
    };
  } catch (e) {
    stop();
    throw e;
  }
}
