<script lang="ts">
  import { m, t } from "../lib/i18n.svelte";
  import type { ModelEvent, ViewState } from "../lib/types";

  let { view, send }: { view: ViewState; send: (e: ModelEvent) => void } = $props();
</script>

<!-- The band stays while nothing is selected (Results mode), so a selection moves nothing below it. -->
{#if view.actions.length > 0 || view.mode !== "StartPanel"}
  <div class="action-bar" role="toolbar" aria-label={t("ui-actions")}>
    {#if view.actions.length === 0}<span class="hint">{t("ui-actions-hint")}</span>{/if}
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
