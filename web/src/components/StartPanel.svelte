<script lang="ts">
  import { m, t } from "../lib/i18n.svelte";
  import { savedKey } from "../lib/ids";
  import type { ModelEvent, StartPanel } from "../lib/types";

  let { panel, notice, send }: { panel: StartPanel; notice: import("../lib/types").Message | null; send: (e: ModelEvent) => void } = $props();
</script>

<section class="start-panel" aria-label={t("ui-start")}>
  {#if notice}<p class="notice" role="status">{m(notice)}</p>{/if}
  <div class="start-columns">
    <div>
      <h2>{t("ui-recent")}</h2>
      <ul>
        {#each panel.history as h (h)}
          <li><button type="button" class="link" onclick={() => send({ HistoryItemChosen: h })}>{h}</button></li>
        {/each}
      </ul>
      <h2>{t("ui-saved-searches")}</h2>
      <ul>
        {#each panel.saved_searches as s (s.name + String(s.id))}
          <li>
            <button type="button" class="link" onclick={() => send({ SavedSearchChosen: savedKey(s) })}>{s.name}</button>
            <code>{s.query}</code>
          </li>
        {/each}
      </ul>
    </div>
    <div>
      <h2>{t("ui-syntax")}</h2>
      <dl class="cheat-sheet">
        {#each panel.cheat_sheet as entry (entry.syntax)}
          <dt><code>{entry.syntax}</code></dt>
          <dd>{m(entry.message)}</dd>
        {/each}
      </dl>
    </div>
    <div>
      <h2>{t("ui-sources")}</h2>
      <ul>
        {#each panel.sources as row (row.source)}
          <li class:unreachable={row.health === "Unreachable"}>
            {row.display_name}
            {#if row.health === "Unreachable"}<span role="img" aria-label={t("ui-unreachable")}>⚠</span>{/if}
            {#if row.last_synced}<small>{m(row.last_synced)}</small>{/if}
            {#if row.update.line}<small>{m(row.update.line)}</small>{/if}
          </li>
        {/each}
      </ul>
    </div>
  </div>
</section>
