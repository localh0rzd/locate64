<script lang="ts">
  import { m, t } from "../lib/i18n.svelte";
  import type { ModelEvent, ViewState } from "../lib/types";

  let { view, send }: { view: ViewState; send: (e: ModelEvent) => void } = $props();
</script>

{#if view.actions.length > 0}
  <div class="action-bar" role="toolbar" aria-label={t("ui-actions")}>
    {#each view.actions as item (item.action)}
      <button
        type="button"
        disabled={!item.enabled}
        title={item.disabled_reason ? m(item.disabled_reason) : undefined}
        onclick={() => send({ ActionInvoked: item.action })}>{t(`ui-${item.action}`)}</button
      >
    {/each}
  </div>
{/if}
