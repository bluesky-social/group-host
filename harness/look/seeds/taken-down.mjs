// Riders, alice's, taken down by dan, the host's operator in a world of
// `--invites`: `just look /g/riders.groups.test --as alice --invites
// --seed taken-down`.

import { serviceAuth } from '../../world.mjs';

export default async ({ world, who }) => {
  const lxm = 'org.atgrp.internal.takeDownGroup';
  const named = await fetch(
    `${world.host}/xrpc/com.atproto.identity.resolveHandle?handle=riders.groups.test`
  );
  const { did } = await named.json();
  const res = await fetch(`${world.host}/xrpc/${lxm}`, {
    method: 'POST',
    headers: {
      'content-type': 'application/json',
      authorization: `Bearer ${await serviceAuth(world.pds, who.dan, world.did, lxm)}`
    },
    body: JSON.stringify({ group: did })
  });
  if (!res.ok) throw new Error(`takeDownGroup, in a world without --invites? ${await res.text()}`);
};
