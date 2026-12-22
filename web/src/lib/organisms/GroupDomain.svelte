<script lang="ts">
  import { enhance } from '$app/forms';
  import FormDialog from '#lib/molecules/FormDialog.svelte';
  import { inPlace } from '#lib/forms.ts';
  import { m } from '#lib/paraglide/messages.js';
  import { ParaglideMessage } from '@inlang/paraglide-js-svelte';
  /**
   * The row under a group's handle on a `domain` of its own that says
   * where the group is served: there (`on`), to move back from, or at its
   * `address` still, to move from by a dialog. `host` is the name whose
   * addresses the domain's DNS records point at.
   */
  let {
    address,
    domain,
    on,
    host
  }: { address: string; domain: string; on: boolean; host: string } = $props();
</script>

<li>
  <span class="row-main">
    <strong>{m.group_domain_title()}</strong>
    {#if on}
      <span class="what"
        ><ParaglideMessage message={m.group_domain_on}>
          {#snippet domainName()}<span class="mono">{domain}</span>{/snippet}
          {#snippet addressName()}<span class="mono">{address}</span>{/snippet}
        </ParaglideMessage></span
      >
    {:else}
      <span class="what"
        ><ParaglideMessage message={m.group_domain_off}>
          {#snippet addressName()}<span class="mono">{address}</span>{/snippet}
        </ParaglideMessage></span
      >
    {/if}
  </span>
  <span class="row-actions">
    {#if on}
      <form method="post" action="?/undomain" use:enhance={inPlace}>
        <button class="quiet small" type="submit" aria-label={m.group_domain_move_back_label()}
          >{m.group_domain_move_back()}</button
        >
      </form>
    {:else}
      <button
        class="quiet small"
        type="button"
        popovertarget="group-domain"
        aria-label={m.group_domain_move_label({ domain })}>{m.group_domain_move()}</button
      >
    {/if}
  </span>
  <FormDialog
    id="group-domain"
    title={m.group_domain_move_title()}
    action="?/domain"
    submit={m.group_domain_move()}
  >
    {#snippet intro()}<ParaglideMessage message={m.group_domain_move_intro}>
        {#snippet domainName()}<span class="mono">{domain}</span>{/snippet}
        {#snippet wwwName()}<span class="mono">www.{domain}</span>{/snippet}
        {#snippet hostName()}<span class="mono">{host}</span>{/snippet}
        {#snippet addressName()}<span class="mono">{address}</span>{/snippet}
      </ParaglideMessage>{/snippet}
    <input type="hidden" name="domain" value={domain} />
  </FormDialog>
</li>
