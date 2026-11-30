<script lang="ts">
  import { m, t } from "../lib/i18n.svelte";
  import type { ModelEvent, ViewState } from "../lib/types";

  let { view, send }: { view: ViewState; send: (e: ModelEvent) => void } = $props();
</script>

<footer class="status-bar" role="status">
  {#if view.streaming}
    <span>{m(view.streaming.progress)}</span>
    <button type="button" class="small" onclick={() => send("StreamCancelRequested")}>{t("ui-cancel")}</button>
  {:else if view.status}
    <span>{m(view.status)}</span>
  {/if}
  {#if view.elapsed_text}<span>{view.elapsed_text}</span>{/if}
  {#if view.selection_status}<span>{m(view.selection_status)}</span>{/if}
  {#if view.warning}<span class="warning">⚠ {m(view.warning)}</span>{/if}
</footer>
