<script lang="ts">
  import { getContext, untrack } from "svelte";
  import { formatDate } from "../../lib/format";
  import { m, page, t } from "../../lib/i18n.svelte";
  import { SAVE_MARKS, type SaveMarksContext } from "../../lib/save-marks.svelte";
  import type { AdminServerView, ModelEvent, ServerDatabaseView, TransformPresetChoice } from "../../lib/types";
  import InlineConfirm from "../InlineConfirm.svelte";
  import SaveMark from "../SaveMark.svelte";
  import StopConfirm from "../StopConfirm.svelte";
  import DatabaseForm from "./DatabaseForm.svelte";
  import RemapSuggestions from "./RemapSuggestions.svelte";

  let { view, send, transformPresets }: { view: AdminServerView; send: (e: ModelEvent) => void; transformPresets: TransformPresetChoice[] } = $props();
  const server = $derived(view.server);
  const databases = $derived(view.databases);
  const global = $derived(databases.global_exclusions);
  const marks = getContext<SaveMarksContext | undefined>(SAVE_MARKS);
  /** No change of the Global exclusions is possible: not the User's to make, or one is on its way. */
  const held_back = $derived(global.read_only || marks?.of(`server-exclusions\n${server}`)?.state === "saving");

  /** The open Database form: a new one (`""`), or the Database whose definition is edited. */
  const held = untrack(() => view.databases.form);
  let form = $state<string | null>(held ? (held.replaces ? held.spec.name : "") : null);
  /** The Database whose Stop awaits the Admin's confirmation. */
  let confirmingStop = $state<string | null>(null);

  const editable = (db: ServerDatabaseView) => !db.read_only || !db.schedule_read_only;
  const editing = $derived(form === null || form === "" ? null : (databases.databases.find((d) => d.spec.name === form) ?? null));

  // The form of a Database that is gone, and a Stop whose Update ended, are let go.
  $effect(() => {
    if (form !== null && form !== "" && !databases.databases.some((d) => d.spec.name === form)) {
      form = null;
      untrack(() => send({ ServerDatabaseFormEdited: { server, form: null } }));
    }
    const stop = confirmingStop && databases.databases.find((d) => d.spec.name === confirmingStop);
    if (confirmingStop && !(stop && stop.update.can_stop && stop.update.stop_needs_confirmation)) confirmingStop = null;
  });

  const stateText = (db: ServerDatabaseView) => {
    const parts: string[] = [];
    if (db.state) parts.push(t(`ui-admin-db-state-${db.state}`));
    if (db.last_updated !== null) parts.push(t("ui-admin-db-last-updated", { when: formatDate(page.language, db.last_updated) }));
    if (db.entries !== null) parts.push(t("ui-admin-db-entries", { count: db.entries }));
    return parts.join(", ");
  };


  function stop(db: ServerDatabaseView) {
    if (db.update.stop_needs_confirmation) confirmingStop = db.spec.name;
    else send({ ServerUpdateStopRequested: { server, database: db.spec.name } });
  }

  function addPattern(e: SubmitEvent) {
    e.preventDefault();
    send({ ServerGlobalExcludeAdded: { server, pattern: global.block.add_text } });
  }
</script>

<section class="admin-databases" aria-labelledby={`databases-title-${server}`}>
  <h3 id={`databases-title-${server}`}>{t("ui-admin-databases")}</h3>
  {#if databases.error}<p class="query-error" role="alert">{m(databases.error)}</p>{/if}
  {#if databases.loading}<p class="muted" role="status">{t("ui-loading")}</p>{/if}


  <ul class="admin-list" aria-label={t("ui-admin-databases")}>
    {#each databases.databases as db (db.spec.name)}
      {@const name = db.spec.name}
      <li class="database">
        <div class="database-head">
          <strong title={name}>{name}</strong>
          <small title={stateText(db)}>{stateText(db)}</small>
          {#if db.update.line}<small role="status" title={m(db.update.line)}>{m(db.update.line)}</small>{/if}
        </div>
        {#if db.managed_reason}<small class="muted">{m(db.managed_reason)}</small>{/if}
        {#if db.update_details.length > 0}
          <dl class="update-details">
            {#each db.update_details as field, i (i)}
              <dt>{m(field.label)}</dt>
              <dd title={m(field.value)}>{m(field.value)}</dd>
            {/each}
          </dl>
        {/if}
        <ul class="database-roots" aria-label={t("ui-wizard-roots", { name })}>
          {#each db.spec.roots as root, i (i)}
            <li>
              <code title={root.published_path ?? root.scan_path}>{root.published_path ?? root.scan_path}</code>
              <button type="button" aria-label={t("ui-wizard-edit-of", { path: root.published_path ?? root.scan_path })} onclick={() => send({ FolderWizardOpened: { server, edit: { database: name, root: i } } })}>{t("ui-wizard-edit")}</button>
            </li>
          {/each}
        </ul>
        <div class="database-actions">
          <button type="button" aria-label={t("ui-admin-db-update-now-of", { name })} disabled={!db.update.can_start} onclick={() => send({ ServerUpdateTriggered: { server, database: name } })}>{t("ui-admin-db-update-now")}</button>
          <button type="button" aria-label={t("ui-admin-db-stop-of", { name })} disabled={!db.update.can_stop} onclick={() => stop(db)}>{t("ui-admin-db-stop")}</button>
          <button type="button" aria-label={t("ui-admin-db-edit-of", { name })} disabled={form !== null || !editable(db)} onclick={() => (form = name)}>{t("ui-admin-rule-edit")}</button>
          <button type="button" aria-label={t("ui-admin-db-delete-of", { name })} disabled={db.read_only} onclick={() => send({ ServerDatabaseDeleteRequested: { server, name } })}>{t("ui-admin-user-delete")}</button>
        </div>
        {#if confirmingStop === name}
          <StopConfirm {name} onstop={() => { confirmingStop = null; send({ ServerUpdateStopRequested: { server, database: name } }); }} onkeep={() => (confirmingStop = null)} />
        {/if}
        {#if databases.pending_delete === name}
          <InlineConfirm label={t("ui-admin-db-delete-of", { name })} confirmLabel={t("ui-admin-user-delete")} onconfirm={() => send({ ServerDatabaseDeleteConfirmed: { server } })} oncancel={() => send({ ServerDatabaseDeleteCancelled: { server } })}>
            {t("ui-admin-db-delete-confirm", { name })}
          </InlineConfirm>
        {/if}

        <RemapSuggestions {server} database={name} saved={db.remap_suggestions} {send} />
      </li>
    {:else}
      {#if !databases.loading}<li class="muted">{t("ui-admin-db-none")}</li>{/if}
    {/each}
  </ul>
  {#each databases.remap_errors as problem, i (i)}<p class="query-error" role="alert">{problem.field === "" ? problem.problem : `${problem.field}: ${problem.problem}`}</p>{/each}
  <div class="button-row">
    <button type="button" disabled={form !== null} onclick={() => (form = "")}>{t("ui-admin-db-new")}</button>
    <button type="button" onclick={() => send({ ServerDatabasesRequested: { server } })}>{t("ui-settings-tokens-reload")}</button>
  </div>
  {#if form !== null}
    {#key form}
      <DatabaseForm {server} {databases} {editing} {send} presets={transformPresets} onclose={() => (form = null)} />
    {/key}
  {/if}

  <div class="global-exclusions" role="group" aria-label={t("ui-admin-global")}>
    <h4>{t("ui-admin-global")}</h4>
    <small class="muted">{m(global.block.hint)}</small>
    {#if global.managed_reason}<small class="muted">{m(global.managed_reason)}</small>{/if}
    <ul class="admin-list actions-end" aria-label={t("ui-admin-global-patterns")}>
      {#each global.block.patterns as pattern, i (pattern)}
        <li>
          <code>{pattern}</code>
          {#if global.pattern_errors[i]}<small class="query-error">{global.pattern_errors[i]}</small>{/if}
          <button type="button" disabled={held_back} onclick={() => send({ ServerGlobalExcludeRemoved: { server, index: i } })}>{t("ui-settings-remove")}</button>
        </li>
      {/each}
    </ul>
    <form class="inline-form" onsubmit={addPattern}>
      <label>
        {t("ui-admin-global-add")}
        <input value={global.block.add_text} placeholder="node_modules/" disabled={held_back} oninput={(e) => send({ ServerGlobalExcludeTextEdited: { server, text: e.currentTarget.value } })} />
      </label>
      <button type="submit" class="accent" disabled={held_back}>{t("ui-admin-global-add-button")}</button>
      <SaveMark parts={["server-exclusions", server]} />
    </form>
    {#if global.block.error}<p class="query-error" role="alert">{m(global.block.error)}</p>{/if}
    <div class="button-row">
    <button type="button" disabled={held_back} onclick={() => send({ ServerGlobalExcludePresetAdded: { server } })}>{t("ui-admin-global-preset")}</button>
    <button type="button" disabled={!global.block.update_all_enabled} onclick={() => send({ ServerGlobalExcludeUpdateAllRequested: { server } })}>{t("ui-admin-global-update-all")}</button>
    </div>
  </div>
</section>
