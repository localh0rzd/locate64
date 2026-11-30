<script lang="ts">
  import { m, t } from "../lib/i18n.svelte";
  import { savedKey, sameSaved } from "../lib/ids";
  import type { ModelEvent, SourceRow, ViewState } from "../lib/types";

  let { view, send }: { view: ViewState; send: (e: ModelEvent) => void } = $props();

  let element: HTMLElement | undefined = $state();
  export function focus() {
    element?.focus();
  }
  /** Whether `element` is inside the sidebar. */
  export function owns(el: Element | null): boolean {
    return el !== null && !!element?.contains(el);
  }
</script>

{#snippet source(row: SourceRow)}
  <li class="source" class:unreachable={row.health === "Unreachable"}>
    <label>
      <input type="checkbox" checked={row.checked} onchange={(e) => send({ SourceToggled: { source: row.source, checked: e.currentTarget.checked } })} />
      <span class="source-name">{row.display_name}</span>
    </label>
    {#if row.health === "Unreachable"}<span class="health" title={t("ui-unreachable")} role="img" aria-label={t("ui-unreachable")}>⚠</span>{/if}
    {#if row.last_synced}<small class="last-synced">{m(row.last_synced)}</small>{/if}
    {#if row.update.line}<small class="update-line">{m(row.update.line)}</small>{/if}
    {#if row.update.can_start}
      <button type="button" class="small" onclick={() => send({ UpdateRequested: { source: row.source } })}>{t("ui-update")}</button>
    {/if}
    {#if row.update.can_stop}
      <button
        type="button"
        class="small"
        onclick={() => {
          if (!row.update.stop_needs_confirmation || confirm(`${t("ui-stop")}?`)) send({ UpdateStopRequested: { source: row.source } });
        }}>{t("ui-stop")}</button
      >
    {/if}
  </li>
{/snippet}

<aside class="sidebar" aria-label={view.phone ? undefined : t("ui-sidebar")} tabindex="-1" bind:this={element} onfocusin={() => send({ FocusChanged: "Panel" })}>
  <h2>{t("ui-sources")}</h2>
  {#each view.sidebar.groups as group (group.server ?? "local")}
    <ul class="sources">
      {#each group.rows as row (row.source)}
        {@render source(row)}
      {/each}
    </ul>
  {/each}
  {#if view.sidebar.can_update_all}
    <button type="button" class="small" onclick={() => send("UpdateAllRequested")}>{t("ui-update-all")}</button>
  {/if}
  <h2>{t("ui-saved-searches")}</h2>
  <ul class="saved">
    {#each view.sidebar.saved_searches as s (JSON.stringify(savedKey(s)))}
      <li>
        <button
          type="button"
          class:active={sameSaved(view.active_saved_search, s)}
          onclick={() => send({ SavedSearchChosen: savedKey(s) })}>{s.name}</button
        >
      </li>
    {/each}
  </ul>
</aside>
