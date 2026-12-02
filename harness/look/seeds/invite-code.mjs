// An invite code to type, in a world that asks for one (`--invites`): made
// by dan, its operator, for one use, and printed. Then `just look /new
// --as alice --invites --desktop --type '[name=code]=<it>' --press Enter`
// spends it, and alice is a founder for the rest of the world: one size
// only, as the next would find the field gone.

import { serviceAuth } from '../../world.mjs';

export default async ({ world, who }) => {
  const lxm = 'org.atgrp.internal.createInviteCode';
  const res = await fetch(`${world.host}/xrpc/${lxm}`, {
    method: 'POST',
    headers: {
      'content-type': 'application/json',
      authorization: `Bearer ${await serviceAuth(world.pds, who.dan, world.did, lxm)}`
    },
    body: JSON.stringify({ useCount: 1 })
  });
  const said = await res.json();
  if (!res.ok)
    throw new Error(`createInviteCode, in a world without --invites? ${JSON.stringify(said)}`);
  console.log(`==> invite code: ${said.code}`);
};
