<script lang="ts">
  import { m } from '#lib/paraglide/messages.js';
  import Title from '#lib/atoms/Title.svelte';
  import AuthorizeRequest from '#lib/organisms/AuthorizeRequest.svelte';
  import SignInDialog from '#lib/organisms/SignInDialog.svelte';
  import AskedScopes from '#lib/molecules/AskedScopes.svelte';
  import BackToApp from '#lib/molecules/BackToApp.svelte';
  import Empty from '#lib/molecules/Empty.svelte';
  import SignIn from '#lib/molecules/SignIn.svelte';
  import SiteBrand from '#lib/molecules/SiteBrand.svelte';
  import SiteLinks from '#lib/molecules/SiteLinks.svelte';
  import UserMenu from '#lib/molecules/UserMenu.svelte';
  import Alone from '#lib/templates/Alone.svelte';
  import { siteLinks } from '#lib/brand.ts';
  import { page } from '$app/state';
  let { data, form } = $props();
  // What the app asked for, word for word, while its request is shown.
  const asked = $derived(form?.redirectUrl ? [] : (data.request?.requested ?? []));
  const footed = $derived(asked.length > 0 || siteLinks(data.brand).length > 0);
</script>

<Title text={m.route_authorize_title()} />

<Alone backgrounds={data.brand.backgrounds} foot={footed ? foot : undefined}>
  {#snippet top()}
    <SiteBrand brand={data.brand} />
    {#if data.viewer}
      <UserMenu
        did={data.viewer.did}
        handle={data.viewer.handle}
        accounts={data.accounts}
        places={false}
      />
    {:else}
      <div class="sign-in"><SignIn quiet /></div>
    {/if}
  {/snippet}
  <h1>{m.route_authorize_title()}</h1>
  {#if form?.redirectUrl}
    <BackToApp to={form.redirectUrl} />
  {:else if data.expired}
    <Empty title={m.route_authorize_expired_title()}>{m.route_authorize_expired_body()}</Empty>
  {:else if data.request}
    <AuthorizeRequest
      client={data.request.client}
      groups={data.request.groups}
      labels={data.request.labels ?? []}
      spaces={data.request.spaces ?? []}
      requestUri={data.requestUri}
      mcp={data.request.mcp ?? false}
    />
  {:else}
    <p>{m.route_authorize_sign_in_first()}</p>
    <p><SignIn /></p>
  {/if}
</Alone>

{#snippet foot()}
  {#if asked.length}<AskedScopes requested={asked} />{/if}
  <SiteLinks brand={data.brand} />
{/snippet}

<SignInDialog back={`${page.url.pathname}${page.url.search}`} signUpAt={data.signUpAt} />
