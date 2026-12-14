<script lang="ts">
  import { tick } from "svelte";
  import { m, t } from "../lib/i18n.svelte";
  import { savedKey, sameSaved } from "../lib/ids";
  import StopConfirm from "./StopConfirm.svelte";
  import LocallyControls from "./LocallyControls.svelte";
  import type { ModelEvent, SourceRow, ViewState } from "../lib/types";

  let { view, send }: { view: ViewState; send: (e: ModelEvent) => void } = $props();

  let element: HTMLElement | undefined = $state();
  // Which row's ⋯ menu is open, and which row's Stop waits for its confirmation: only what is drawn.
  let menu = $state<string | null>(null);
  let confirmingStop = $state<string | null>(null);

  const rows = $derived(view.sidebar.groups.flatMap((g) => g.rows));

  // A row that can no longer start or stop (its Update ended) closes what was open on it, so that a later
  // Update does not bring a stale confirmation back.
  $effect(() => {
    const row = (id: string | null) => rows.find((r) => r.source === id);
    const open = row(menu);
    if (menu !== null && !(open && (open.update.can_start || open.update.can_stop))) menu = null;
    const asking = row(confirmingStop);
    if (confirmingStop !== null && !(asking && asking.update.can_stop && asking.update.stop_needs_confirmation)) confirmingStop = null;
  });

  /** Opens or closes a row's menu; an opened menu takes the focus on its first item. */
  function toggle(id: string, holder: HTMLElement) {
    menu = menu === id ? null : id;
    if (menu !== null) void tick().then(() => holder.querySelector<HTMLElement>("[role=menuitem]")?.focus());
  }

  /** Escape closes the menu and gives the focus back (the page's keys do not see it); arrows move between items. */
  function menuKey(e: KeyboardEvent, id: string) {
    if (menu !== id) return; // a closed menu leaves the keys to the page
    const holder = e.currentTarget as HTMLElement;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      menu = null;
      holder.querySelector<HTMLElement>("[aria-haspopup]")?.focus();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      e.stopPropagation();
      const items = [...holder.querySelectorAll<HTMLElement>("[role=menuitem]")];
      const at = items.indexOf(document.activeElement as HTMLElement);
      const next = e.key === "ArrowDown" ? (at + 1) % items.length : (at <= 0 ? items.length : at) - 1;
      items[next]?.focus();
    }
  }

  /** The model said whether this Stop needs a confirmation; the dialog only asks. */
  function stop(row: SourceRow) {
    menu = null;
    if (row.update.stop_needs_confirmation) confirmingStop = row.source;
    else send({ UpdateStopRequested: { source: row.source } });
  }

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
    <div class="source-main">
      <label>
        <input type="checkbox" checked={row.checked} onchange={(e) => send({ SourceToggled: { source: row.source, checked: e.currentTarget.checked } })} />
        <span class="source-name" title={row.display_name}>{row.display_name}</span>
      </label>
      {#if row.health === "Unreachable"}<span class="health" title={t("ui-unreachable")} role="img" aria-label={t("ui-unreachable")}>⚠</span>{/if}
      {#if row.update.can_start || row.update.can_stop}
        <span class="row-menu" role="presentation" onkeydown={(e) => menuKey(e, row.source)}>
          <button type="button" class="small" aria-haspopup="menu" aria-expanded={menu === row.source} aria-label={t("ui-more-for", { name: row.display_name })} onclick={(e) => toggle(row.source, e.currentTarget.parentElement!)}>⋯</button>
          {#if menu === row.source}
            <ul role="menu" class="menu">
              {#if row.update.can_start}
                <li role="none"><button type="button" role="menuitem" onclick={() => { menu = null; send({ UpdateRequested: { source: row.source } }); }}>{t("ui-admin-db-update-now")}</button></li>
              {/if}
              {#if row.update.can_stop}
                <li role="none"><button type="button" role="menuitem" onclick={() => stop(row)}>{t("ui-admin-db-stop")}</button></li>
              {/if}
            </ul>
          {/if}
        </span>
      {/if}
    </div>
    {#if row.last_synced || row.search_locally || row.update.line}
      <div class="source-sub">
        {#if row.search_locally}<LocallyControls {row} locally={row.search_locally} {send} />{/if}
        {#if row.last_synced}<small class="last-synced">{m(row.last_synced)}</small>{/if}
        {#if row.update.line}<small class="update-line">{m(row.update.line)}</small>{/if}
      </div>
    {/if}
    {#if confirmingStop === row.source}
      <StopConfirm name={row.display_name} onstop={() => { confirmingStop = null; send({ UpdateStopRequested: { source: row.source } }); }} onkeep={() => (confirmingStop = null)} />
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
