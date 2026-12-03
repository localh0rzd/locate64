<script lang="ts">
  import { onMount } from "svelte";
  import { t } from "../lib/i18n.svelte";
  import type { ModelEvent, SearchLocallyView, SourceRow, ViewState } from "../lib/types";
  import LocallyControls from "./LocallyControls.svelte";

  /**
   * The Settings page's "Search locally" section: the Databases with the same toggles as the sidebar's, their Export sizes,
   * what the browser stores of each, and the browser's quota. It renders the search window's model and sends it the same
   * events, so that this list and the sidebar never disagree; opening it asks the model for the storage figures.
   */
  let { view, send }: { view: ViewState; send: (e: ModelEvent) => void } = $props();

  const rows = $derived(
    view.sidebar.groups.flatMap((g) => g.rows).filter((r): r is SourceRow & { search_locally: SearchLocallyView } => r.search_locally !== null),
  );
  const storage = $derived(view.search_locally_storage ?? null);

  onMount(() => {
    send("SearchLocallyListOpened");
    return () => send("SearchLocallyListClosed");
  });
</script>

<section id="search-locally" aria-labelledby="search-locally-title">
  <h2 id="search-locally-title">{t("ui-settings-locally")}</h2>
  {#if storage === null}
    <p class="muted" role="status">{t("ui-settings-locally-reading")}</p>
  {:else if storage.usage === null || storage.quota === null}
    <p class="storage-estimate">{t("ui-settings-locally-storage-unknown")}</p>
  {:else}
    <p class="storage-estimate">{t("ui-settings-locally-storage", { usage: storage.usage, quota: storage.quota })}</p>
  {/if}
  <ul class="locally-list">
    {#each rows as row (row.source)}
      <li class="source" data-database={row.source}>
        <LocallyControls {row} locally={row.search_locally} {send} />
        <small class="export-size">
          {row.search_locally.export_size == null ? t("ui-settings-locally-export-unknown") : t("ui-settings-locally-export", { bytes: row.search_locally.export_size })}
        </small>
        {#if row.search_locally.enabled && !(row.search_locally.syncing && row.search_locally.stored_bytes == null)}
          <small class="stored-bytes">
            {row.search_locally.stored_bytes == null ? t("ui-settings-locally-stored-unknown") : t("ui-settings-locally-stored", { bytes: row.search_locally.stored_bytes })}
          </small>
        {/if}
      </li>
    {:else}
      <li class="muted">{t("ui-settings-locally-none")}</li>
    {/each}
  </ul>
</section>
