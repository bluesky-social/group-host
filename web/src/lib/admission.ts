// An admission: an app's signed word that someone may start groups here,
// brought in the address (`/new?admit=<token>`, `/move?admit=<token>`).
// The host checks it (`org.atgrp.internal.redeemAdmission`); the console
// reads its payload only to say whose it is when the host refuses it.

import type * as getActor from '#lib/lexicons/org/atgrp/internal/getActor.ts';
import type * as getViewer from '#lib/lexicons/org/atgrp/internal/getViewer.ts';
import type * as redeemAdmission from '#lib/lexicons/org/atgrp/internal/redeemAdmission.ts';
import type { InferMethodOutputBody } from '@atproto/lex';
import { xrpc, type Answer } from '#lib/data.ts';
import { refusal, type Failure } from '#lib/errors.ts';

type Load = { fetch: typeof fetch };
type Actor = { did: string; handle?: string };

/** What came of an admission, as the page says it. */
export type Admission =
  /** Taken: the person now starts groups here, on `issuer`'s word. */
  | { taken: true; issuer: string }
  /** For `person`, not `you`, who is signed in. */
  | { taken: false; issuer: string; person: Actor; you: Actor }
  /** Expired, or not one this host takes: from `issuer`, where its payload says. */
  | { taken: false; issuer?: string; invalid: true }
  /** Refused for another reason, as the reader is told it. */
  | { taken: false; said: string };

/** `url` without its admission, once it is spent or of no use. */
export function withoutAdmission(url: { href: string }): URL {
  const clean = new URL(url.href);
  clean.searchParams.delete('admit');
  return clean;
}

/**
 * What `token`'s payload says of who signed it and whom it names,
 * unchecked: for saying so, never for deciding anything.
 */
function payloadOf(token: string): { iss?: unknown; sub?: unknown } {
  try {
    const part = token.split('.')[1].replace(/-/g, '+').replace(/_/g, '/');
    const bytes = Uint8Array.from(atob(part), (c) => c.charCodeAt(0));
    return JSON.parse(new TextDecoder().decode(bytes)) ?? {};
  } catch {
    return {};
  }
}

/** An issuer as a reader knows it: a did:web by its host (`grain.social`), else its DID. */
export function issuerName(did: string): string {
  const web = did.match(/^did:web:([^:]+)$/);
  return web ? decodeURIComponent(web[1]) : did;
}

const isDid = (it: unknown): it is `did:${string}:${string}` =>
  typeof it === 'string' && it.startsWith('did:');

/**
 * Who is signed in, as `viewer` (getViewer's answer) says, having spent
 * the admission `event`'s address brings if they need it to start groups
 * here; and what came of it, if it was spent. Someone signed out, or
 * starting groups here already, spends nothing.
 */
export async function admitting(
  event: Load & { url: URL },
  { actor, accounts }: Answer<typeof getViewer.main>
) {
  const token = event.url.searchParams.get('admit');
  if (!token || !actor || actor.canCreateGroup) return { actor: actor ?? null, admission: null };
  const admission = await admit(event, token, actor, accounts ?? []);
  return { actor: { ...actor, canCreateGroup: admission.taken }, admission };
}

/**
 * Spends `token` for `you`, signed in and not yet starting groups here.
 * Refused as for another, the person it names by their handle where it is
 * known: one of `accounts`, the others this browser is signed in to, or
 * someone the host shows; else by their DID.
 */
async function admit(
  event: Load,
  token: string,
  you: Actor,
  accounts: Actor[]
): Promise<Admission> {
  const res = await event.fetch('/xrpc/org.atgrp.internal.redeemAdmission', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ token })
  });
  if (res.ok) {
    const { issuer }: InferMethodOutputBody<typeof redeemAdmission.main, never> = await res.json();
    return { taken: true, issuer: issuerName(issuer) };
  }
  const failure: Failure = await res.json().catch(() => null);
  const { iss, sub } = payloadOf(token);
  const issuer = isDid(iss) ? issuerName(iss) : undefined;
  if (failure?.error === 'AdmissionForAnother' && issuer && isDid(sub)) {
    const shown = accounts.find((a) => a.did === sub);
    const person = shown ??
      (await xrpc<typeof getActor.main>(
        event,
        'org.atgrp.internal.getActor',
        { actor: sub },
        true
      )) ?? {
        did: sub
      };
    return { taken: false, issuer, person, you };
  }
  if (failure?.error === 'InvalidAdmission') return { taken: false, issuer, invalid: true };
  return { taken: false, said: refusal(failure, res.status) };
}
