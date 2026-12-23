import type * as getViewer from '#lib/lexicons/org/atgrp/internal/getViewer.ts';
import type * as getAccountMove from '#lib/lexicons/org/atgrp/internal/getAccountMove.ts';
import type * as checkImport from '#lib/lexicons/org/atgrp/internal/checkImport.ts';
import type { Actions, PageServerLoad } from './$types';
import { fail, redirect } from '@sveltejs/kit';
import { act, domainOf, xrpc } from '#lib/data.ts';
import { refused } from '#lib/errors.ts';
import { admitting } from '#lib/admission.ts';

type Did = `did:${string}:${string}`;

/**
 * Who is moving an account here, having spent the admission an app sent
 * them with if they needed it, the account they signed in to move if any,
 * how far its copy is while one is under way, or why the last one failed,
 * and, until its move starts, what moving it would make of it.
 */
export const load: PageServerLoad = async (event) => {
  const viewer = await xrpc<typeof getViewer.main>(event, 'org.atgrp.internal.getViewer', {});
  const { actor, admission } = await admitting(event, viewer);
  if (!actor?.canCreateGroup) return { actor, admission, moving: null, plan: null };
  const moving = await xrpc<typeof getAccountMove.main>(
    event,
    'org.atgrp.internal.getAccountMove',
    {}
  );
  if (!moving.did) return { actor, admission, moving: null, plan: null };
  const did = moving.did as Did;
  const address = event.url.searchParams.get('address')?.trim() || undefined;
  const { copying, failed: stopped } = moving;
  const plan =
    moving.started || copying
      ? null
      : await xrpc<typeof checkImport.main>(event, 'org.atgrp.internal.checkImport', {
          did,
          address
        });
  return {
    actor,
    admission,
    moving: { did, handle: moving.handle, pds: moving.pds, keys: moving.otherKeys ?? [] },
    copying,
    stopped,
    plan,
    asked: address,
    domain: await domainOf(event)
  };
};

const text = (form: FormData, key: string) => String(form.get(key) ?? '').trim();

/**
 * An invite code spent, on a host that starts groups by invite; starting
 * the move, finishing it with the emailed code, and stopping.
 */
export const actions: Actions = {
  redeem: async (event) => {
    const form = await event.request.formData();
    return act(event, 'org.atgrp.internal.redeemInviteCode', {
      code: text(form, 'code')
    });
  },
  start: async (event) => {
    const form = await event.request.formData();
    const keys = form.getAll('keepKey').map(String);
    return act(event, 'org.atgrp.internal.startAccountMove', {
      address: text(form, 'address') || undefined,
      keepKeys: keys.map((key) => ({ key }))
    });
  },
  finish: async (event) => {
    const form = await event.request.formData();
    const res = await event.fetch('/xrpc/org.atgrp.internal.finishAccountMove', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ code: text(form, 'code') })
    });
    if (!res.ok) return fail(res.status, { failed: await refused(res) });
    const done: { handle: string } = await res.json();
    redirect(303, `/g/${done.handle}`);
  },
  cancel: async (event) => act(event, 'org.atgrp.internal.cancelAccountMove')
};
