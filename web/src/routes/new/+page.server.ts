import type * as getViewer from '#lib/lexicons/org/atgrp/internal/getViewer.ts';
import type * as describeServer from '#lib/lexicons/com/atproto/server/describeServer.ts';
import type { Actions, PageServerLoad } from './$types';
import { fail, redirect } from '@sveltejs/kit';
import { act, xrpc } from '#lib/data.ts';
import { finished } from '#lib/handles.ts';
import { refused } from '#lib/errors.ts';
import { admitting } from '#lib/admission.ts';

type Event = Parameters<PageServerLoad>[0];

/** The domain this host names its groups under. */
async function domainOf(event: Pick<Event, 'fetch'>) {
  const described = await xrpc<typeof describeServer.main>(
    event,
    'com.atproto.server.describeServer',
    {}
  );
  return described.availableUserDomains[0];
}

/**
 * Who is starting a group, whether this host lets them, having spent the
 * admission an app sent them with if they needed it, and the domain its
 * address is under.
 */
export const load: PageServerLoad = async (event) => {
  const viewer = await xrpc<typeof getViewer.main>(event, 'org.atgrp.internal.getViewer', {});
  const { actor, admission } = await admitting(event, viewer);
  return { actor, admission, domain: await domainOf(event) };
};

/**
 * An invite code spent, on a host that starts groups by invite; and the
 * group started, its founder the person signed in, going to its page.
 */
export const actions: Actions = {
  redeem: async (event) => {
    const form = await event.request.formData();
    return act(event, 'org.atgrp.internal.redeemInviteCode', {
      code: String(form.get('code') ?? '').trim()
    });
  },
  create: async (event) => {
    const form = await event.request.formData();
    const text = (k: string) => String(form.get(k) ?? '').trim();
    const input = {
      // As the form made it, and again for a page drawn without script.
      handle: `${finished(text('label'))}${await domainOf(event)}`,
      displayName: text('displayName'),
      description: text('description') || undefined,
      joinPolicy: text('joinPolicy') || undefined
    };
    const res = await event.fetch('/xrpc/org.atgrp.internal.createGroup', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(input)
    });
    if (!res.ok) return fail(res.status, { failed: await refused(res) });
    redirect(303, `/g/${input.handle}`);
  }
};
