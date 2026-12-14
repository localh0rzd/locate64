<script lang="ts">
  import { m, t } from "../../lib/i18n.svelte";
  import type { AdminServerView, ModelEvent } from "../../lib/types";

  /** The Admin's Public URL field: the address people open, used in links they copy. */
  let { view, send }: { view: AdminServerView; send: (e: ModelEvent) => void } = $props();
  const server = $derived(view.server);
  const pu = $derived(view.public_url);
  let draft = $state("");
  let shown: string | null = null;
  let saving = false;
  // What the Server has replaces what was typed only when what was typed is still what was last shown
  // (the Admin has not touched it), or when the Admin's own Set was answered without an error.
  $effect(() => {
    const settled = saving && !pu.saving && pu.error === null;
    saving = pu.saving;
    if (pu.url === shown && !settled) return;
    if (settled || shown === null || draft === shown) draft = pu.url;
    shown = pu.url;
  });
  // Set is a button (Return in the field does the same): leaving the field sets nothing, so what
  // the Server answers never moves a button the pointer is on. Every Set is sent.
  // readonly while saving keeps the focus in the field; a Return meanwhile sends nothing
  const commit = () => {
    if (!pu.saving) send({ AdminPublicUrlSet: { server, url: draft } });
  };
</script>

<section aria-labelledby={`public-url-title-${server}`}>
  <h3 id={`public-url-title-${server}`}>{t("ui-admin-public-url")}</h3>
  <form class="field public-url-form" novalidate onsubmit={(e) => { e.preventDefault(); commit(); }}>
    <input
      aria-label={t("ui-admin-public-url")}
      type="url"
      inputmode="url"
      placeholder="https://example.com/files"
      bind:value={draft}
      disabled={pu.locked || !pu.loaded}
      readonly={pu.saving}
      aria-describedby={`public-url-hint-${server}`}
    />
    <button type="submit" disabled={pu.locked || !pu.loaded || pu.saving}>{t("ui-admin-public-url-set")}</button>
  </form>
  <p id={`public-url-hint-${server}`} class="muted">{m(pu.hint)}</p>
  <!-- the room stays whether or not there is a line: what the Server answers moves nothing -->
  <div class="public-url-status">
    {#if pu.saving}<p class="muted" role="status">{t("ui-admin-public-url-saving")}</p>{/if}
    {#if pu.locked_reason}<p class="muted">{m(pu.locked_reason)}</p>{/if}
    {#if pu.warning}<p class="muted" role="status">{m(pu.warning)}</p>{/if}
    {#if pu.error}<p class="query-error" role="alert">{m(pu.error)}</p>{/if}
  </div>
</section>
