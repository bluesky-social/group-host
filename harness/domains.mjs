// Domains of groups' own, as DNS would have them for a world's host
// (./world.mjs): which group each names, as its `_atproto` record would,
// and whether its traffic reaches the host, as its A record would. The
// host asks here for both (HANDLE_RESOLVERS, DOMAIN_CHECK_AT); a flow
// says what a domain does with a POST of `{domain, did, reaches}`, taking
// the place of what was said of it before.

import { createServer } from 'node:http';

/// Serves the domains of the host `did`: where they are asked for, `at`,
/// and `close`. None names a group until it is said to.
export async function serveDomains(did) {
  const domains = new Map();
  const server = createServer(async (req, res) => {
    const answer = (status, body) =>
      res.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(body));
    const { pathname, searchParams } = new URL(req.url, 'http://domains');
    if (req.method === 'POST') {
      let body = '';
      for await (const chunk of req) body += chunk;
      const { domain, ...does } = JSON.parse(body);
      domains.set(domain, does);
      return answer(200, {});
    }
    if (pathname === '/xrpc/com.atproto.identity.resolveHandle') {
      const named = domains.get(searchParams.get('handle'))?.did;
      return named ? answer(200, { did: named }) : answer(400, { error: 'HandleNotFound' });
    }
    // The domain itself, asked by its name: the host, once it reaches it.
    if (pathname === '/xrpc/com.atproto.server.describeServer')
      return domains.get(req.headers.host)?.reaches ? answer(200, { did }) : answer(404, {});
    return answer(404, {});
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  return { at: `http://127.0.0.1:${server.address().port}`, close: () => server.close() };
}
