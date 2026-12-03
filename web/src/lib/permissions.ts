import {
  BlobPermission,
  IncludeScope,
  RepoPermission,
  RpcPermission,
  ScopePermissionsTransition,
  SpacePermission,
  type SpaceCollectionParam
} from '@atproto/oauth-scopes';
import { spaceThing } from '#lib/activity.ts';
import { intl } from '#lib/locale.ts';
import { m } from '#lib/paraglide/messages.js';

/**
 * What an app asking for some scopes could do, said as an account's own
 * PDS says it on its consent page: a row for each kind of thing (email,
 * identity, the account, Bluesky, chat, each permission set, the
 * repository, calling services, spaces), in its order and with its
 * words, read with the same parser. Each row's details are the tables
 * the PDS opens under its "?". Said of a group: the app would act as it.
 */

export type Kind =
  | 'email'
  | 'identity'
  | 'account'
  | 'bluesky'
  | 'chat'
  | 'set'
  | 'repository'
  | 'authenticate'
  | 'spaces';

/** Which of a collection's writes are let. */
export type Ticks = { create: boolean; update: boolean; delete: boolean };
/** A collection, or any (`*`), and the writes to it. */
export type Data = { collection: string; ticks: Ticks };
/**
 * How far a row of space scopes reaches, least to most, as the PDS rates
 * it: one owner's spaces, the group's own or a type's anywhere, or every
 * space on the network.
 */
export type Reach = 'owner' | 'broad' | 'universal';
/** The spaces one row of space scopes reaches, and what it may do in them. */
export type Spaces = {
  /** Its type, or any (`*`). */
  type: string;
  /** What its type's lexicon calls it. */
  title?: string;
  /** Whose spaces: the group's (`self`), anyone's (`*`), or another's DID. */
  owner: string;
  reach: Reach;
  read: boolean;
  readSelf: boolean;
  /** What it may do to the spaces themselves. */
  manage: Ticks;
  data: Data[];
};
/** A type of space, as its lexicon declares it, as the host gives it. */
export type Declared = { nsid: string; title?: string; collections: { collection: string }[] };

export type Permission = {
  kind: Kind;
  title: string;
  /** A line on what it lets the app do; for spaces, a line for each space instead. */
  says?: string;
  /** The one owner whose spaces it reaches, by DID, when it is not the group. */
  owner?: string;
  /** What the details say first, above their tables. */
  about?: string;
  data?: Data[];
  /** Whether it may upload files. */
  files?: boolean;
  /** The methods it may call, each with the service it calls. */
  calls?: { method: string; service: string }[];
  spaces?: Spaces[];
};

/** A permission set's title and what it says it is for, as the host gives them. */
export type Label = { scope: string; title?: string; text: string };

/**
 * The PDS's rows for `scopes`, asked for as the group `did`, each type of
 * space named as `declared` has it.
 */
export function permissions(
  scopes: string[],
  labels: Label[],
  group: { did: string },
  declared: Declared[] = []
): Permission[] {
  const p = new ScopePermissionsTransition(scopes);
  const out: Permission[] = [];
  const email = (['manage', 'read'] as const).find((action) =>
    p.allowsAccount({ attr: 'email', action })
  );
  if (email)
    out.push({
      kind: 'email',
      title: m.permissions_email_title(),
      says: email === 'manage' ? m.permissions_email_manage() : m.permissions_email_read()
    });
  if (p.allowsIdentity({ attr: '*' }))
    out.push({
      kind: 'identity',
      title: m.permissions_identity_title(),
      says: m.permissions_identity_full()
    });
  else if (p.allowsIdentity({ attr: 'handle' }))
    out.push({
      kind: 'identity',
      title: m.permissions_identity_title(),
      says: m.permissions_identity_handle()
    });
  if (p.allowsAccount({ attr: 'status', action: 'manage' }))
    out.push({
      kind: 'account',
      title: m.permissions_account_title(),
      says: m.permissions_account_status()
    });

  const onlyBluesky = blueskyOnly(scopes, p);
  const broad =
    p.hasTransitionGeneric ||
    (['create', 'update', 'delete'] as const).some((action) =>
      p.allowsRepo({ collection: '*', action })
    );
  const bskyRepo = scopes.some(
    (s) =>
      s === 'transition:generic' ||
      (RepoPermission.fromString(s)?.collection.some((c) => c === '*' || bluesky(c)) ?? false)
  );
  const bskyRpc = scopes.some(privateBluesky);
  if (bskyRepo || bskyRpc) {
    const details = !broad && onlyBluesky;
    out.push({
      kind: 'bluesky',
      title: m.permissions_bluesky_title(),
      says:
        broad && bskyRpc
          ? m.permissions_bluesky_broad_private()
          : broad
            ? m.permissions_bluesky_broad()
            : bskyRepo && bskyRpc
              ? m.permissions_bluesky_parts_private()
              : bskyRepo
                ? m.permissions_bluesky_parts()
                : m.permissions_bluesky_private(),
      ...(details && {
        about: m.permissions_bluesky_about(),
        data: repoData(scopes),
        files: files(scopes, p),
        calls: calls(scopes)
      })
    });
  }
  if (p.hasTransitionChatBsky || scopes.some(chat))
    out.push({ kind: 'chat', title: m.permissions_chat_title(), says: m.permissions_chat_says() });

  for (const s of new Set(scopes)) {
    const set = IncludeScope.fromString(s);
    if (!set) continue;
    const label = labels.find((l) => l.scope === s);
    out.push({
      kind: 'set',
      title: label?.title ?? set.nsid,
      says: label?.text ?? m.permissions_set_unknown()
    });
  }

  if (!onlyBluesky) {
    const data = repoData(scopes);
    const all =
      p.hasTransitionGeneric ||
      p.allowsAccount({ attr: 'repo', action: 'manage' }) ||
      (['create', 'update', 'delete'] as const).every((action) =>
        p.allowsRepo({ collection: '*', action })
      );
    if (all)
      out.push({
        kind: 'repository',
        title: m.permissions_repository_title(),
        says: m.permissions_repository_all()
      });
    else if (data.length)
      out.push({
        kind: 'repository',
        title: m.permissions_repository_title(),
        says: m.permissions_repository_publish(),
        about: m.permissions_repository_about(),
        data,
        files: files(scopes, p)
      });
    if (p.hasTransitionGeneric)
      out.push({
        kind: 'authenticate',
        title: m.permissions_authenticate_title(),
        says: m.permissions_authenticate_any()
      });
    else {
      const c = calls(scopes);
      if (c.length)
        out.push({
          kind: 'authenticate',
          title: m.permissions_authenticate_title(),
          says: hostsOwn(c) ?? m.permissions_authenticate_other(),
          about: m.permissions_authenticate_about(),
          calls: c
        });
    }
    // A card for each owner of spaces but the group, then one for the
    // rest, the most far-reaching first, as the PDS has them.
    const rows = spaceRows(scopes, group, declared);
    const owners = new Map<string, Spaces[]>();
    for (const s of rows.filter((s) => s.reach === 'owner'))
      owners.set(s.owner, [...(owners.get(s.owner) ?? []), s]);
    for (const [owner, spaces] of owners)
      out.push({
        kind: 'spaces',
        title: m.permissions_spaces_title(),
        owner,
        about: m.permissions_spaces_about(),
        spaces
      });
    const broad = rows
      .filter((s) => s.reach !== 'owner')
      .sort((a, b) => REACH.indexOf(b.reach) - REACH.indexOf(a.reach));
    if (broad.length)
      out.push({
        kind: 'spaces',
        title: m.permissions_spaces_title(),
        about: m.permissions_spaces_about(),
        spaces: broad
      });
  }
  return out;
}

/** What each of the host's own methods a group session may call lets it do, in words. */
const HOST_METHODS: Record<string, () => string> = {
  'org.atgrp.listJoinRequests': () => m.permissions_host_join_requests(),
  'org.atgrp.denyJoinRequest': () => m.permissions_host_deny(),
  'org.atgrp.internal.listInvites': () => m.permissions_host_invites(),
  'org.atgrp.mod.querySubjects': () => m.permissions_host_reports(),
  'org.atgrp.mod.querySubjectHistory': () => m.permissions_host_reports(),
  'org.atgrp.internal.getModSubjectBlob': () => m.permissions_host_reports(),
  'org.atgrp.mod.updateSubject': () => m.permissions_host_resolve()
};

const listed = (parts: string[]) =>
  new Intl.ListFormat(intl(), { type: 'conjunction' }).format([...new Set(parts)]);

/** The calls said plainly, when every one is one of the host's own methods. */
function hostsOwn(calls: { method: string }[]): string | undefined {
  const said = calls.map((c) => HOST_METHODS[c.method]?.());
  if (said.some((s) => s === undefined)) return undefined;
  return m.permissions_authenticate_host({ what: listed(said as string[]) });
}

/**
 * What a session's scope lets an app do as the group, in a line for the
 * list of apps: post and change records, if it writes anything at all;
 * else what it reads of the group's spaces, and what the methods it calls
 * show it.
 */
export function reach(scope: string): string {
  const scopes = scope.split(' ');
  const p = new ScopePermissionsTransition(scopes);
  const spaces = scopes.flatMap((s) => SpacePermission.fromString(s) ?? []);
  const writes =
    p.hasTransitionGeneric ||
    scopes.some((s) => IncludeScope.fromString(s) || RepoPermission.fromString(s)) ||
    spaces.some((sp) => sp.manage || sp.action.some((a) => a !== 'read' && a !== 'read_self'));
  if (writes) return m.group_apps_can_write();
  const more = scopes.flatMap(
    (s) =>
      RpcPermission.fromString(s)?.lxm.map(
        (lxm) => HOST_METHODS[lxm]?.() ?? m.group_apps_call_other()
      ) ?? []
  );
  if (p.hasTransitionChatBsky) more.push(m.group_apps_call_other());
  // The group's own spaces first, as a person thinks of the group.
  const rank = (type: string) => ['org.atgrp.meta', 'org.atgrp.members'].indexOf(type) >>> 0;
  const types = [...new Set(spaces.map((sp) => sp.spaceType))].sort((a, b) => rank(a) - rank(b));
  const read = types.includes('*')
    ? m.group_apps_spaces_every()
    : types.length
      ? m.group_apps_spaces({ things: listed(types.map(spaceThing)) })
      : undefined;
  if (read && more.length) return m.group_apps_can_read_and({ spaces: read, more: listed(more) });
  if (read) return m.group_apps_can_read({ spaces: read });
  if (more.length) return m.group_apps_can({ more: listed(more) });
  return m.group_apps_can_identify();
}

/** What the PDS warns of before an app gets so much: every space anywhere, or the whole identity. */
export function warnings(scopes: string[]): string[] {
  const p = new ScopePermissionsTransition(scopes);
  const out: string[] = [];
  if (
    scopes.some((s) => {
      const sp = SpacePermission.fromString(s);
      return sp?.spaceType === '*' && sp.authority === '*';
    })
  )
    out.push(m.permissions_warning_spaces());
  if (p.allowsIdentity({ attr: '*' })) out.push(m.permissions_warning_identity());
  return out;
}

const bluesky = (nsid: string) =>
  nsid === 'com.atproto.moderation.createReport' ||
  nsid.startsWith('app.bsky.') ||
  nsid.startsWith('chat.bsky.');
const appview = (aud: string) => aud === 'did:web:bsky.app#bsky_appview';
const PRIVATE = [
  'getPreferences',
  'block',
  'muteActor',
  'muteActorList',
  'muteThread',
  'unmuteActor',
  'unmuteActorList',
  'unmuteThread',
  'getMutes'
];

function privateBluesky(s: string) {
  if (s === 'transition:generic') return true;
  const rpc = RpcPermission.fromString(s);
  return (
    !!rpc &&
    rpc.lxm.some(
      (m) =>
        m === '*' || PRIVATE.some((p) => m === `app.bsky.actor.${p}` || m === `app.bsky.graph.${p}`)
    )
  );
}

function chat(s: string) {
  const rpc = RpcPermission.fromString(s);
  return !!rpc && !appview(rpc.aud) && rpc.lxm.some((m) => m === '*' || m.startsWith('chat.bsky.'));
}

/** Whether every repo and rpc scope is Bluesky's own, which the Bluesky row then says alone. */
function blueskyOnly(scopes: string[], p: ScopePermissionsTransition) {
  if (p.allowsAccount({ attr: 'repo', action: 'manage' })) return false;
  let one = false;
  for (const s of scopes) {
    const rpc = RpcPermission.fromString(s);
    const repo = RepoPermission.fromString(s);
    if (rpc) {
      one = true;
      if (!appview(rpc.aud) && !rpc.lxm.every((m) => m !== '*' && bluesky(m))) return false;
    } else if (repo) {
      one = true;
      if (!repo.collection.every((c) => c !== '*' && bluesky(c))) return false;
    }
  }
  return one;
}

const none = (): Ticks => ({ create: false, update: false, delete: false });

/** Each collection the repo scopes name, with the writes to it; any (`*`) lends its writes to each. */
function repoData(scopes: string[]): Data[] {
  const by = new Map<string, Ticks>();
  for (const s of scopes) {
    const repo = RepoPermission.fromString(s);
    for (const c of repo?.collection ?? []) {
      const t = by.get(c) ?? none();
      for (const a of repo!.action) t[a] = true;
      by.set(c, t);
    }
  }
  return sorted(by);
}

function sorted(by: Map<string, Ticks>): Data[] {
  const any = by.get('*');
  return [...by]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([collection, t]) => ({
      collection,
      ticks: {
        create: t.create || !!any?.create,
        update: t.update || !!any?.update,
        delete: t.delete || !!any?.delete
      }
    }));
}

const files = (scopes: string[], p: ScopePermissionsTransition) =>
  p.hasTransitionGeneric || scopes.some((s) => BlobPermission.fromString(s) !== null);

/** Each method the rpc scopes name, with the service it is called on, in words. */
function calls(scopes: string[]) {
  const by = new Map<string, Set<string>>();
  for (const s of scopes) {
    const rpc = RpcPermission.fromString(s);
    if (!rpc) continue;
    const lxm = by.get(rpc.aud) ?? new Set();
    for (const m of rpc.lxm) lxm.add(m);
    by.set(rpc.aud, lxm);
  }
  return [...by]
    .sort(([a], [b]) => a.localeCompare(b))
    .flatMap(([aud, lxm]) =>
      (lxm.has('*') ? ['*'] : [...lxm].sort()).map((method) => ({ method, service: service(aud) }))
    );
}

function service(aud: string) {
  if (aud === '*') return m.permissions_service_any();
  if (aud.startsWith('did:web:api.bsky.app#')) return m.permissions_service_bluesky();
  if (aud.startsWith('did:web:api.bsky.chat#')) return m.permissions_service_bluesky_chat();
  if (aud.startsWith('did:web:') && aud.includes('#'))
    return aud.slice('did:web:'.length, aud.indexOf('#'));
  return aud;
}

const REACH: Reach[] = ['owner', 'broad', 'universal'];
const WRITES = ['create', 'update', 'delete'] as const;

/** How far spaces of `type` that `owner` has reach, as the PDS rates it. */
function reaching(type: string, owner: string): Reach {
  if (owner === '*') return type === '*' ? 'universal' : 'broad';
  return owner === 'self' ? 'broad' : 'owner';
}

/**
 * The space scopes, one row for each type, owner and key, their reads and
 * writes merged, as the PDS has them: a scope naming no collection writes
 * those its type's lexicon declares, and the group's own spaces are its
 * `self`.
 */
function spaceRows(scopes: string[], group: { did: string }, declared: Declared[]): Spaces[] {
  const rows = new Map<string, Spaces & { writes: Map<string, Ticks> }>();
  for (const s of scopes) {
    const raw = SpacePermission.fromString(s);
    if (!raw) continue;
    const kind = declared.find((d) => d.nsid === raw.spaceType);
    const holds = (kind?.collections ?? []).map((c) => c.collection) as SpaceCollectionParam[];
    const sp = raw.withDefaultCollections(holds);
    const owner = sp.authority === group.did ? 'self' : sp.authority;
    const key = `${sp.spaceType}|${owner}|${sp.skey}`;
    const row = rows.get(key) ?? {
      type: sp.spaceType,
      ...(kind?.title && { title: kind.title }),
      owner,
      reach: reaching(sp.spaceType, owner),
      read: false,
      readSelf: false,
      manage: none(),
      data: [],
      writes: new Map()
    };
    rows.set(key, row);
    if (sp.action.includes('read')) row.read = true;
    if (sp.action.includes('read_self')) row.readSelf = true;
    for (const op of sp.manage ?? []) row.manage[op] = true;
    // A collection matters only to the actions that write to it.
    const writes = WRITES.filter((a) => sp.action.includes(a));
    for (const c of writes.length ? (sp.collection ?? []) : []) {
      const t = row.writes.get(c) ?? none();
      for (const a of writes) t[a] = true;
      row.writes.set(c, t);
    }
  }
  return [...rows]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([, { writes, ...row }]) => ({ ...row, data: sorted(writes) }));
}
