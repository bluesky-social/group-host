<script lang="ts">
  import { enhance } from '$app/forms';
  import { inPlace } from '#lib/forms.ts';
  import { m } from '#lib/paraglide/messages.js';
  /**
   * The way in to starting groups on a host that starts them by invite:
   * an invite code, sent to the page's `redeem` action. Taken, the page is
   * drawn again as it is for someone the host starts groups for. `failed`
   * is what the host said of the last code, if it refused it.
   */
  let { failed }: { failed?: string } = $props();
</script>

<form class="stack" method="post" action="?/redeem" use:enhance={inPlace}>
  {#if failed}<p class="danger">{failed}</p>{/if}
  <p>{m.invite_code_form_intro()}</p>
  <label class="field">
    {m.invite_code_form_code()}
    <input
      class="mono"
      name="code"
      required
      maxlength="64"
      autocomplete="off"
      autocapitalize="none"
      spellcheck="false"
      placeholder={m.invite_code_form_placeholder()}
    />
  </label>
  <button type="submit">{m.invite_code_form_continue()}</button>
</form>
