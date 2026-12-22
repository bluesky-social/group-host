<script lang="ts">
  import { ParaglideMessage } from '@inlang/paraglide-js-svelte';
  import { enhance } from '$app/forms';
  import { invalidateAll } from '$app/navigation';
  import { inPlace } from '#lib/forms.ts';
  import { intl } from '#lib/locale.ts';
  import { m } from '#lib/paraglide/messages.js';
  import { refusal, type Failure } from '#lib/errors.ts';
  /**
   * An account signed in to move here: before its move starts, what
   * moving it would make of it, its address here to choose, under
   * the host's `domain`, the box holding what was `asked` until the host
   * gives a label for it, and which of the `keys` its owner added to it to
   * keep; while it's copied, how far that is (`copying`), drawn again as
   * it goes; once started, the code its server emailed, to finish.
   * `stopped` is why the last copy failed, if it did, and `failed` what
   * the host said of the last try, if it refused it.
   */
  type Key = { key: string; keep: boolean };
  type Moving = { did: string; handle?: string; pds?: string; keys: Key[] };
  type Plan = {
    handle?: string;
    address?: string;
    label?: string;
    keeps: boolean;
    refused?: Failure;
  };
  type Copying = { step: string; done: number; of: number };
  let {
    moving,
    plan,
    copying,
    stopped,
    domain,
    asked,
    failed
  }: {
    moving: Moving;
    plan: Plan | null;
    copying?: Copying;
    stopped?: Failure;
    domain: string;
    asked?: string;
    failed?: string;
  } = $props();
  const name = $derived(moving.handle ?? moving.did);
  /** Why the address asked can't be had, by the host's name for it. */
  const why = $derived(
    plan?.refused &&
      refusal(plan.refused, 400, {
        HandleNotAvailable: m.account_move_taken,
        InvalidHandle: m.account_move_invalid
      })
  );
  /** Why the last try was refused, or the last copy failed. */
  const said = $derived(
    failed ??
      (stopped &&
        refusal(stopped, 400, {
          BlobTooLarge: m.account_move_blob_too_large,
          Interrupted: m.account_move_interrupted
        }))
  );
  /** What is being copied, and how much of it is, by the step it's at. */
  function soFar({ step, done, of }: Copying): string {
    const count = { done: done.toLocaleString(intl()), of: of.toLocaleString(intl()) };
    if (step === 'records') return m.account_move_records();
    if (step === 'spaces') return m.account_move_spaces(count);
    return of ? m.account_move_files(count) : m.account_move_files_starting();
  }
  /** While it's copied, the page is drawn again every so often. */
  $effect(() => {
    if (!copying) return;
    const again = setTimeout(() => invalidateAll(), 2000);
    return () => clearTimeout(again);
  });
</script>

{#snippet account()}<span class="mono">@{name}</span>{/snippet}

{#snippet cancel()}<button class="quiet" type="submit" formaction="?/cancel" formnovalidate
    >{m.account_move_cancel()}</button
  >{/snippet}

<div class="stack">
  {#if said}<p class="danger">{said}</p>{/if}
  {#if plan}
    <p>
      <ParaglideMessage message={m.account_move_moving} {account}>
        {#snippet server()}<span class="mono">{moving.pds}</span>{/snippet}
      </ParaglideMessage>
    </p>
    {#if why}
      <p class="danger">{why}</p>
    {/if}
    {#if plan.handle}
      <p>
        <ParaglideMessage message={plan.keeps ? m.account_move_here_own : m.account_move_here}>
          {#snippet handle()}<span class="mono">@{plan.handle}</span>{/snippet}
        </ParaglideMessage>
      </p>
    {/if}
    <form class="stack" method="get">
      <label class="field">
        {m.account_move_address()}
        <span class="address">
          <input
            name="address"
            value={plan.label ?? asked}
            maxlength="63"
            pattern="[A-Za-z0-9\-]+"
          />
          <span class="mute mono">{domain}</span>
        </span>
        {#if plan.keeps}<span class="mute small">{m.account_move_address_own()}</span>{/if}
      </label>
      <div class="actions start">
        <button class="quiet" type="submit">{m.account_move_check()}</button>
      </div>
    </form>
    <form class="stack" method="post" action="?/start" use:enhance={inPlace}>
      <input type="hidden" name="address" value={plan.label} />
      {#if moving.keys.length}
        <fieldset class="choices">
          <legend>{m.account_move_keys()}</legend>
          <p class="mute small">{m.account_move_keys_body()}</p>
          {#if moving.keys.some((k) => !k.keep)}
            <p class="attention">{m.account_move_keys_unsure()}</p>
          {/if}
          {#each moving.keys as k (k.key)}
            <label
              ><input type="checkbox" name="keepKey" value={k.key} checked={k.keep} />
              <span class="described"><code class="key">{k.key}</code></span></label
            >
          {/each}
        </fieldset>
      {/if}
      <p>{m.account_move_copy_body()}</p>
      <div class="actions start">
        {@render cancel()}
        <button type="submit" disabled={!!plan.refused}>{m.account_move_copy()}</button>
      </div>
    </form>
  {:else if copying}
    <p>
      <ParaglideMessage message={m.account_move_copying} {account}>
        {#snippet server()}<span class="mono">{moving.pds}</span>{/snippet}
      </ParaglideMessage>
    </p>
    <label class="field"
      >{soFar(copying)}
      <progress max={copying.of || 1} value={copying.of ? copying.done : undefined}
      ></progress></label
    >
    <p class="mute">{m.account_move_leave()}</p>
    <form method="post" use:enhance={inPlace}>
      <div class="actions start">{@render cancel()}</div>
    </form>
  {:else}
    <p><ParaglideMessage message={m.account_move_copied} {account} /></p>
    <form class="stack" method="post" action="?/finish" use:enhance={inPlace}>
      <label class="field"
        >{m.account_move_code()}
        <input name="code" required autocomplete="one-time-code" maxlength="64" /></label
      >
      <div class="actions start">
        {@render cancel()}
        <button type="submit">{m.account_move_finish()}</button>
      </div>
    </form>
  {/if}
</div>
