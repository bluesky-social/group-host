<script lang="ts">
  import { ParaglideMessage } from '@inlang/paraglide-js-svelte';
  import { m } from '#lib/paraglide/messages.js';
  import Title from '#lib/atoms/Title.svelte';
  import Admission from '#lib/molecules/Admission.svelte';
  import InviteCodeForm from '#lib/organisms/InviteCodeForm.svelte';
  import NewGroupForm from '#lib/organisms/NewGroupForm.svelte';
  import SignIn from '#lib/molecules/SignIn.svelte';
  import Page from '#lib/templates/Page.svelte';
  let { data, form } = $props();
</script>

<Title text={m.route_new_title()} />

<Page title={m.route_new_title()}>
  <Admission
    admission={data.admission}
    spent={!!data.actor?.canCreateGroup}
    failed={!!form?.failed}
  />
  {#if !data.actor}
    <p>{m.route_new_sign_in_first()}</p>
    <p><SignIn /></p>
  {:else if !data.actor.canCreateGroup}
    <InviteCodeForm failed={form?.failed} />
  {:else}
    <NewGroupForm failed={form?.failed} domain={data.domain} />
    <p>
      <ParaglideMessage message={m.route_new_or_move}>
        {#snippet link({ children })}<a href="/move">{@render children?.()}</a>{/snippet}
      </ParaglideMessage>
    </p>
  {/if}
</Page>
