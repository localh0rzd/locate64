<script lang="ts">
  import { getContext } from "svelte";
  import { formatDate } from "../../lib/format";
  import { m, page, t } from "../../lib/i18n.svelte";
  import { SERVER_API, type ServerApi } from "../../lib/server-api";
  import type { AdminServerView, ModelEvent } from "../../lib/types";
  import ErrorListDialog from "./ErrorListDialog.svelte";

  /** One Server's Update history: a disclosure per Database, read from the Server when it is opened. */
  let { view, send }: { view: AdminServerView; send: (e: ModelEvent) => void } = $props();
  const server = $derived(view.server);
  const api = getContext<ServerApi>(SERVER_API);
  /** The Database whose Error list is open. */
  let errorsOf = $state<string | null>(null);
</script>

<section class="update-history" aria-labelledby={`update-history-title-${server}`}>
  <h3 id={`update-history-title-${server}`}>{t("ui-admin-update-history")}</h3>
  <ul class="admin-list">
    {#each view.databases.databases as db (db.spec.name)}
      {@const name = db.spec.name}
      <li>
        <h4>{name}</h4>
        <details ontoggle={(e) => e.currentTarget.open && send({ ServerUpdateHistoryRequested: { server, database: name } })}>
          <summary>{t("ui-admin-db-history", { count: db.history.length })}</summary>
          {#if db.history.length === 0}
            <p class="muted">{t("ui-admin-db-history-none")}</p>
          {:else}
            <ul class="admin-list" aria-label={t("ui-admin-db-history-of", { name })}>
              {#each db.history as record, i (i)}
                <li>
                  <span>{formatDate(page.language, record.finished)}</span>
                  <small>{t(`ui-admin-db-trigger-${record.trigger}`)}</small>
                  {#if record.succeeded}
                    <span>{t("ui-admin-db-update-succeeded", { count: record.entries ?? 0, seconds: Math.round(record.duration_ms / 1000) })}</span>
                    {#if record.excluded_dirs > 0}
                      <span class="muted">{t("ui-admin-db-update-excluded", { count: record.excluded_dirs })}</span>
                    {/if}
                    {#if record.error_count > 0}
                      <span class="warn">{t("ui-admin-db-update-errors", { count: record.error_count })}</span>
                      <ul>
                        {#each record.errors as problem, j (j)}<li><code>{problem.path}</code>: {problem.message}</li>{/each}
                        {#if record.error_count > record.errors.length}<li class="muted">{t("ui-admin-db-more-errors", { count: record.error_count - record.errors.length })}</li>{/if}
                      </ul>
                      {#if record.error_list}<button type="button" class="link" onclick={() => (errorsOf = name)}>{t("ui-error-list-show-all")}</button>{/if}
                    {/if}
                  {:else}
                    <span class="query-error">{record.failure ? m({ id: "settings-databases-update-failed", args: { problem: record.failure } }) : t("settings-databases-update-failed-unknown")}</span>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        </details>
      </li>
    {/each}
  </ul>
  {#if errorsOf !== null}<ErrorListDialog database={errorsOf} {api} onclose={() => (errorsOf = null)} />{/if}
</section>
