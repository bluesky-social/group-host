<script lang="ts">
  import { ParaglideMessage } from '@inlang/paraglide-js-svelte';
  import { m } from '#lib/paraglide/messages.js';
  import Icon from '#lib/atoms/Icon.svelte';
  import Tag from '#lib/atoms/Tag.svelte';
  import Dialog from '#lib/molecules/Dialog.svelte';
  import type { ComponentProps } from 'svelte';
  import type { Data, Kind, Permission, Reach, Spaces } from '#lib/permissions.ts';
  /**
   * What an app would be let do, a row for each kind of thing, as an
   * account's PDS lists it: its icon, its title, a line on it (for spaces,
   * a line for each, with what it may do there), and its details in a
   * dialog. `id` keeps the dialogs of two lists apart; `withheld` draws
   * the rows of what it would not get, quieter.
   */
  let {
    id,
    list,
    withheld = false
  }: { id: string; list: Permission[]; withheld?: boolean } = $props();
  const icons: Record<Kind, ComponentProps<typeof Icon>['name']> = {
    email: 'mail',
    identity: 'id-card',
    account: 'user',
    bluesky: 'bluesky',
    chat: 'chat',
    set: 'set',
    repository: 'book',
    authenticate: 'badge',
    spaces: 'users'
  };
  const detailed = (p: Permission) => !!(p.data?.length || p.calls?.length || p.spaces?.length);
  // As the PDS sums them up: past three, two, then how many more.
  const SHOWN = 3;
  const shown = (spaces: Spaces[]) => (spaces.length > SHOWN ? spaces.slice(0, SHOWN - 1) : spaces);
  // How far a space's access reaches, as its tags' tone.
  const tones: Record<Reach, ComponentProps<typeof Tag>['tone']> = {
    owner: undefined,
    broad: 'attention',
    universal: 'danger'
  };
  const writes = (s: Spaces) => s.data.length > 0;
  const manages = (s: Spaces) => s.manage.create || s.manage.update || s.manage.delete;
</script>

{#snippet nsid(name: string)}
  <code
    >{#each name.split('.') as part, i (i)}{#if i}.<wbr />{/if}{part}{/each}</code
  >
{/snippet}

{#snippet kind(s: Spaces)}
  <strong
    >{#if s.title}{s.title}{:else}{#each s.type.split('.') as part, i (i)}{#if i}.<wbr
          />{/if}{part}{/each}{/if}</strong
  >
{/snippet}

{#snippet label(s: Spaces, ownerShown: boolean)}
  {#snippet type()}{@render kind(s)}{/snippet}
  {#if ownerShown}
    {#if s.type === '*'}{m.permissions_spaces_all()}{:else}<ParaglideMessage
        message={m.permissions_spaces_type}
        {type}
      />{/if}
  {:else if s.owner === 'self'}
    {#if s.type === '*'}{m.permissions_spaces_all_own()}{:else}<ParaglideMessage
        message={m.permissions_spaces_type_own}
        {type}
      />{/if}
  {:else if s.type === '*'}{m.permissions_spaces_all_network()}{:else}<ParaglideMessage
      message={m.permissions_spaces_type_any}
      {type}
    />{/if}
{/snippet}

{#snippet access(s: Spaces)}
  {@const tone = tones[s.reach]}
  <span class="tags">
    {#if s.read}<Tag text={m.permissions_access_read()} {tone} />{:else if s.readSelf}<Tag
        text={m.permissions_access_read_self()}
        {tone}
      />{/if}
    {#if writes(s)}<Tag text={m.permissions_access_write()} {tone} />{/if}
    {#if manages(s)}<Tag text={m.permissions_access_manage()} {tone} />{/if}
    {#if !s.read && !s.readSelf && !writes(s) && !manages(s)}<Tag
        text={m.permissions_access_none()}
        tone="quiet"
      />{/if}
  </span>
{/snippet}

{#snippet ticks(data: Data[])}
  <table class="ticks">
    <thead
      ><tr
        ><th>{m.permissions_data()}</th><th>{m.common_create()}</th><th>{m.permissions_update()}</th
        ><th>{m.common_delete()}</th></tr
      ></thead
    >
    <tbody>
      {#each data as d (d.collection)}
        <tr>
          <td
            >{#if d.collection === '*'}<em class="mute">{m.permissions_any_collection()}</em
              >{:else}{@render nsid(d.collection)}{/if}</td
          >
          {#each [d.ticks.create, d.ticks.update, d.ticks.delete] as on, i (i)}
            <td
              >{#if on}<Icon name="check" />{/if}</td
            >
          {/each}
        </tr>
      {/each}
    </tbody>
  </table>
{/snippet}

<ul class="permissions" class:withheld>
  {#each list as p, i (i)}
    <li>
      <Icon name={icons[p.kind]} lg />
      <div class="row-main">
        <span class="who"
          >{#if p.owner}<ParaglideMessage message={m.permissions_spaces_on_owner}
              >{#snippet owner()}<code>{p.owner}</code>{/snippet}</ParaglideMessage
            >{:else}{p.title}{/if}</span
        >
        {#if p.spaces?.length}
          <span class="what space-lines">
            {#each shown(p.spaces) as s (s.type + s.owner)}
              <span class="space-line">
                <span>{@render label(s, !!p.owner)}</span>
                {@render access(s)}
              </span>
            {/each}
            {#if p.spaces.length > SHOWN}<span
                >{m.permissions_spaces_more({
                  count: p.spaces.length - shown(p.spaces).length
                })}</span
              >{/if}
          </span>
        {:else}
          <span class="what">{p.says}</span>
        {/if}
      </div>
      {#if detailed(p)}
        <div class="row-actions">
          <button class="quiet" type="button" popovertarget="{id}-{i}"
            >{m.permissions_details()}</button
          >
        </div>
        <Dialog id="{id}-{i}" title={p.title}>
          {#if withheld}<p>{m.permissions_withheld()}</p>{/if}
          {#if p.about}<p class="mute">{p.about}</p>{/if}
          {#if p.owner}<p class="mute small did">
              <ParaglideMessage message={m.permissions_space_did}
                >{#snippet did()}<code>{p.owner}</code>{/snippet}</ParaglideMessage
              >
            </p>{/if}
          {#if p.data?.length}{@render ticks(p.data)}{/if}
          {#if p.files}<p>{m.permissions_files()}</p>{/if}
          {#if p.calls?.length}
            <table class="ticks calls">
              <thead><tr><th>{m.permissions_call()}</th><th>{m.permissions_on()}</th></tr></thead>
              <tbody>
                {#each p.calls as c (c.method + c.service)}
                  <tr
                    ><td
                      >{#if c.method === '*'}<em class="mute">{m.permissions_any_method()}</em
                        >{:else}{@render nsid(c.method)}{/if}</td
                    ><td>{c.service}</td></tr
                  >
                {/each}
              </tbody>
            </table>
          {/if}
          {#each p.spaces ?? [] as s (s.type + s.owner)}
            {#snippet bold({ children }: { children?: import('svelte').Snippet })}<strong
                >{@render children?.()}</strong
              >{/snippet}
            <div class="space-access">
              <p>{@render label(s, !!p.owner)}</p>
              {#if s.manage.create}<p class="mute small">
                  <ParaglideMessage message={m.permissions_manage_create} b={bold} />
                </p>{/if}
              {#if s.manage.update}<p class="mute small">
                  <ParaglideMessage message={m.permissions_manage_update} b={bold} />
                </p>{/if}
              {#if s.manage.delete}<p class="mute small">
                  <ParaglideMessage message={m.permissions_manage_delete} b={bold} />
                </p>{/if}
              {#if !s.read && s.readSelf}<p class="mute small">{m.permissions_read_self()}</p>{/if}
              {#if writes(s)}{@render ticks(s.data)}{:else if s.read && !manages(s)}<p
                  class="mute small"
                >
                  {m.permissions_read_only()}
                </p>{:else if !s.read && !s.readSelf && !manages(s)}<p class="mute small">
                  {m.permissions_no_access()}
                </p>{/if}
            </div>
          {/each}
        </Dialog>
      {/if}
    </li>
  {/each}
</ul>
