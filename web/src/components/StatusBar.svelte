<script lang="ts">
  import { m, t } from "../lib/i18n.svelte";
  import type { ModelEvent, ViewState } from "../lib/types";

  let { view, send, busy = false }: { view: ViewState; send: (e: ModelEvent) => void; busy?: boolean } = $props();
</script>

<footer class="status-bar" role="status">
  {#if busy}<span class="spinner" aria-hidden="true"></span><span class="sr-only">{t("ui-searching")}</span>{/if}
  {#if view.streaming}
    <span>{m(view.streaming.progress)}</span>
    <button type="button" class="small" onclick={() => send("StreamCancelRequested")}>{t("ui-cancel")}</button>
  {:else if view.status}
    <span>{m(view.status)}</span>
  {/if}
  {#if view.rate_limited}<span class="warning" role="alert">{m(view.rate_limited)}</span>{/if}
  {#if view.sign_in_again}<span class="warning" role="alert">{m(view.sign_in_again)}</span>{/if}
  {#if view.source_gone}<span class="warning" role="alert">{m(view.source_gone)}</span>{/if}
  {#if view.elapsed_text}<span>{view.elapsed_text}</span>{/if}
  {#if view.selection_status}<span>{m(view.selection_status)}</span>{/if}
  {#if view.warning}<span class="warning">⚠ {m(view.warning)}</span>{/if}
</footer>
