<script lang="ts">
  import { m, t } from "../../lib/i18n.svelte";
  import type { AdminServerView, ModelEvent } from "../../lib/types";

  /** The Admin's Public URL field: the address people open, used in links they copy. */
  let { view, send }: { view: AdminServerView; send: (e: ModelEvent) => void } = $props();
  const server = $derived(view.server);
  const pu = $derived(view.public_url);
  let draft = $state("");
  let shown: string | null = null;
  // What the Server has replaces what was typed only when it differs from what was last shown (every view is a new object).
  $effect(() => {
    if (pu.url === shown) return;
    shown = pu.url;
    draft = pu.url;
  });
  const commit = () => {
    if (draft.trim() !== pu.url) send({ AdminPublicUrlSet: { server, url: draft } });
  };
</script>

<section aria-labelledby={`public-url-title-${server}`}>
  <h3 id={`public-url-title-${server}`}>{t("ui-admin-public-url")}</h3>
  <label class="field">
    <span class="sr-only">{t("ui-admin-public-url")}</span>
    <input
      type="url"
      inputmode="url"
      placeholder="https://example.com/files"
      bind:value={draft}
      disabled={pu.locked || !pu.loaded}
      aria-describedby={`public-url-hint-${server}`}
      onchange={commit}
    />
  </label>
  <p id={`public-url-hint-${server}`} class="muted">{m(pu.hint)}</p>
  {#if pu.locked_reason}<p class="muted">{m(pu.locked_reason)}</p>{/if}
  {#if pu.warning}<p class="muted" role="status">{m(pu.warning)}</p>{/if}
  {#if pu.error}<p class="query-error" role="alert">{m(pu.error)}</p>{/if}
</section>
