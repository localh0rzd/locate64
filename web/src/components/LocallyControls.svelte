<script lang="ts">
  import { m, t } from "../lib/i18n.svelte";
  import type { ModelEvent, SearchLocallyView, SourceRow } from "../lib/types";
  import SyncConfirm from "./SyncConfirm.svelte";

  /**
   * One Database's "search locally" controls (toggle, progress, retry, warning, confirmation), as the model's row says them.
   * The sidebar and the Settings page both render this, so that the two never disagree: both only send the model's events.
   */
  let { row, locally, send }: { row: SourceRow; locally: SearchLocallyView; send: (e: ModelEvent) => void } = $props();
  const label = $derived(locally.restoring ? t("ui-search-locally-loading", { name: row.display_name }) : t("ui-search-locally-of", { name: row.display_name }));
</script>

<label class="search-locally">
  <input type="checkbox" data-locally={row.source} disabled={locally.restoring} checked={locally.enabled || locally.confirmation !== null || locally.restoring} aria-label={t("ui-search-locally-of", { name: row.display_name })} onchange={(e) => send({ SearchLocallyToggled: { source: row.source, enabled: e.currentTarget.checked } })} />
  <small title={label}>{label}</small>
</label>
{#if locally.syncing}
  <progress class="sync-progress" max="100" value={row.sync_progress ?? undefined} aria-label={t("ui-search-locally-syncing", { name: row.display_name })}></progress>
{/if}
{#if locally.sync_failed}<small class="sync-failed">{t("ui-search-locally-sync-failed")}</small>{/if}
{#if locally.sync_available && !locally.syncing}<small class="sync-available">{t("ui-search-locally-available")}</small>{/if}
{#if locally.enabled && !locally.syncing}
  <!-- also after a failed sync: the Chunks fetched so far are kept, and only turning the toggle off deletes them -->
  <button type="button" class="small" aria-label={t("ui-search-locally-sync-now-of", { name: row.display_name })} onclick={() => send({ SyncRequested: { source: row.source } })}>{t("ui-search-locally-sync-now")}</button>
{/if}
{#if row.storage_warning}<small class="storage-warning" role="note">{m(row.storage_warning)}</small>{/if}
{#if locally.confirmation}
  <SyncConfirm
    name={row.display_name}
    confirmation={locally.confirmation}
    onconfirm={() => send({ SearchLocallyConfirmed: { source: row.source } })}
    ondecline={() => send({ SearchLocallyDeclined: { source: row.source } })}
    onretry={() => send({ SearchLocallyToggled: { source: row.source, enabled: true } })}
    opener={() => [...document.querySelectorAll<HTMLElement>("[data-locally]")].find((e) => e.dataset.locally === row.source) ?? null}
  />
{/if}
