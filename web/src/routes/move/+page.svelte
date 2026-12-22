<script lang="ts">
  import { ParaglideMessage } from '@inlang/paraglide-js-svelte';
  import { m } from '#lib/paraglide/messages.js';
  import Title from '#lib/atoms/Title.svelte';
  import Admission from '#lib/molecules/Admission.svelte';
  import MoveSignIn from '#lib/molecules/MoveSignIn.svelte';
  import AccountMove from '#lib/organisms/AccountMove.svelte';
  import InviteCodeForm from '#lib/organisms/InviteCodeForm.svelte';
  import SignIn from '#lib/molecules/SignIn.svelte';
  import Page from '#lib/templates/Page.svelte';
  let { data, form } = $props();
</script>

{#snippet backUp()}
  <p class="attention">
    <ParaglideMessage message={m.route_move_back_up}>
      {#snippet link({ children })}<a
          href="https://tangled.org/pds.dad/pds-moover"
          target="_blank"
          rel="noopener noreferrer">{@render children?.()}</a
        >{/snippet}
    </ParaglideMessage>
  </p>
{/snippet}

<Title text={m.route_move_title()} />

<Page title={m.route_move_title()}>
  <Admission
    admission={data.admission}
    spent={!!data.actor?.canCreateGroup}
    failed={!!form?.failed}
  />
  {#if !data.actor}
    <p>{m.route_move_sign_in_first()}</p>
    <p><SignIn /></p>
  {:else if !data.actor.canCreateGroup}
    <InviteCodeForm failed={form?.failed} />
  {:else if !data.moving}
    <p>{m.route_move_intro()}</p>
    {@render backUp()}
    <MoveSignIn back="/move" />
  {:else}
    {#if data.plan}{@render backUp()}{/if}
    <AccountMove
      moving={data.moving}
      plan={data.plan}
      copying={data.copying}
      stopped={data.stopped}
      domain={data.domain}
      asked={data.asked}
      failed={form?.failed}
    />
  {/if}
</Page>
