<script lang="ts">
  import { m } from '#lib/paraglide/messages.js';
  import SiteLinks from '#lib/molecules/SiteLinks.svelte';
  import type { Brand } from '#lib/brand.ts';
  /** The foot of every page: the host it is, by its address and the name its operator gives it (`brand`), and the links to the operator's pages. */
  let { host, brand }: { host: string; brand: Brand } = $props();
</script>

<footer class="wrap foot">
  <span
    >{brand.name
      ? m.site_footer_runs_named({ service: brand.name, host })
      : m.site_footer_runs({ host })}</span
  >
  <SiteLinks {brand} />
</footer>
