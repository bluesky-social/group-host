<script lang="ts">
  import { ParaglideMessage } from '@inlang/paraglide-js-svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { m } from '#lib/paraglide/messages.js';
  import { withoutAdmission, type Admission } from '#lib/admission.ts';
  import Person from '#lib/molecules/Person.svelte';
  /**
   * What came of the admission an app sent someone here with
   * (`?admit=`): who invited them, once it is taken, or why it can't be.
   * Taken, or of no use to someone who already starts groups here
   * (`spent`), it leaves the address, without the page drawn again; a
   * refused one stays, so signing in as the person it names spends it.
   * Its refusal gives way once a form on the page has `failed`, which
   * then says why.
   */
  let {
    admission,
    spent,
    failed = false
  }: { admission: Admission | null; spent: boolean; failed?: boolean } = $props();
  $effect(() => {
    if (spent && page.url.searchParams.has('admit'))
      goto(withoutAdmission(page.url), { replace: true, shallow: true, reset: false });
  });
</script>

{#if admission?.taken}
  <p class="success">{m.admission_taken({ issuer: admission.issuer })}</p>
{:else if admission && !failed}
  <p class="danger">
    {#if 'person' in admission}
      <ParaglideMessage message={m.admission_for_another} inputs={{ issuer: admission.issuer }}>
        {#snippet person()}<Person actor={admission.person} />{/snippet}
        {#snippet you()}<Person actor={admission.you} />{/snippet}
      </ParaglideMessage>
    {:else if 'invalid' in admission}
      {admission.issuer
        ? m.admission_invalid({ issuer: admission.issuer })
        : m.admission_invalid_unread()}
    {:else}
      {admission.said}
    {/if}
  </p>
{/if}
