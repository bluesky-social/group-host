// alice signed in at /move to a new account, quay, whose owner added a
// rotation key of their own to it: the move's page then asks which of its
// keys to keep.
import moving from './moving.mjs';

const OWN = 'did:key:zQ3shcciz4AvrLyDnUdZLpQys3kyCsesojRNzJAieyDStGxGo';

export default async ({ world, page }) => {
  const quay = { handle: 'quay.test', password: 'quay-password' };
  const made = await fetch(`${world.pds}/xrpc/com.atproto.server.createAccount`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ ...quay, email: 'quay@test.com', recoveryKey: OWN })
  });
  if (!made.ok) throw new Error(`making quay: ${await made.text()}`);
  await moving({ world, who: { harbor: quay }, page });
};
