<script lang="ts">
  import { m, t } from "../../lib/i18n.svelte";
  import type { AdminServerView, ModelEvent } from "../../lib/types";

  /** The Admin's Public URL field: the address people open, used in links they copy. */
  let { view, send }: { view: AdminServerView; send: (e: ModelEvent) => void } = $props();
  const server = $derived(view.server);
  const pu = $derived(view.public_url);
  // The model holds what is typed. Return and leaving the field commit it; the model sends only
  // text typed since the last commit, so leaving the field unchanged sends nothing. Return says
  // the text is typed first, so it also asks again for an address that was refused.
  const typed = (url: string) => send({ AdminPublicUrlEdited: { server, url } });
  const commit = (url: string) => send({ AdminPublicUrlSet: { server, url } });
  let field: HTMLInputElement;
</script>

<section aria-labelledby={`public-url-title-${server}`}>
  <h3 id={`public-url-title-${server}`}>{t("ui-admin-public-url")}</h3>
  <form class="field public-url-form" novalidate onsubmit={(e) => { e.preventDefault(); typed(field.value); commit(field.value); }}>
    <input
      bind:this={field}
      aria-label={t("ui-admin-public-url")}
      type="url"
      inputmode="url"
      placeholder="https://example.com/files"
      value={pu.text}
      oninput={(e) => typed(e.currentTarget.value)}
      onblur={(e) => commit(e.currentTarget.value)}
      disabled={pu.locked || !pu.loaded}
      aria-describedby={`public-url-hint-${server}`}
    />
  </form>
  <p id={`public-url-hint-${server}`} class="muted">{m(pu.hint)}</p>
  <!-- the room stays whether or not there is a line: what the Server answers moves nothing -->
  <div class="public-url-status">
    {#if pu.locked_reason}<p class="muted">{m(pu.locked_reason)}</p>{/if}
    {#if pu.saving}<p class="muted" role="status">{t("ui-admin-public-url-saving")}</p>
    {:else if pu.warning}<p class="muted" role="status">{m(pu.warning)}</p>{/if}
    {#if pu.error}<p class="query-error" role="alert">{m(pu.error)}</p>{/if}
  </div>
</section>
