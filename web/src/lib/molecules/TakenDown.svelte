<script lang="ts">
  import { m } from '#lib/paraglide/messages.js';
  import Empty from '#lib/molecules/Empty.svelte';
  /**
   * A group the host's operators took down, in the place of all it shows:
   * the way back to one's groups, to its admins as to anyone, as only the
   * operators bring it back.
   */
</script>

<Empty title={m.taken_down_title()}>
  {m.taken_down_body()}
  {#snippet action()}
    <a class="button quiet" href="/">{m.taken_down_back()}</a>
  {/snippet}
</Empty>
