<script lang="ts">
  import { untrack } from "svelte";
  import { m, t } from "../../lib/i18n.svelte";
  import type { ModelEvent, ServerDatabaseSpec, ServerDatabasesView, ServerDatabaseView, TransformPresetChoice } from "../../lib/types";

  let {
    server,
    databases,
    editing,
    send,
    presets,
    onclose,
  }: {
    server: string;
    databases: ServerDatabasesView;
    /** The Database whose definition is edited; `null` for a new one. */
    editing: ServerDatabaseView | null;
    send: (e: ModelEvent) => void;
    /** The Transforms offered, with their IDs, from the model. */
    presets: TransformPresetChoice[];
    onclose: () => void;
  } = $props();

  type Choice = TransformPresetChoice["preset"];
  const idOf = (preset: Choice) => presets.find((p) => p.preset === preset)?.id ?? null;

  interface DraftRoot {
    scan_path: string;
    published_path: string;
    exclude: string[];
    add_text: string;
    global_exclude: boolean;
  }

  // What the model holds comes back when the form is drawn again (another category was open); else the Database's own.
  const held = untrack(() => databases.form);

  const initial = (): { name: string; schedule: string; choice: Choice; custom: string; one_filesystem: boolean; roots: DraftRoot[] } => {
    const spec = held?.spec ?? editing?.spec;
    if (!spec) return { name: "", schedule: "", choice: "None", custom: "", one_filesystem: true, roots: [emptyRoot()] };
    const id = spec.transform;
    return {
      name: spec.name ?? "",
      schedule: spec.schedule ?? "",
      choice: id === null ? "None" : (presets.find((p) => p.id === id)?.preset ?? "Custom"),
      custom: id !== null && !presets.some((p) => p.id === id) ? id : "",
      one_filesystem: spec.one_filesystem,
      // a new form's Published path that follows the Scan path was left blank
      roots: spec.roots.map((r) => ({ scan_path: r.scan_path, published_path: held && !editing && r.published_path === r.scan_path ? "" : r.published_path, exclude: [...r.exclude], add_text: "", global_exclude: r.global_exclude })),
    };
  };
  const emptyRoot = (): DraftRoot => ({ scan_path: "", published_path: "", exclude: [], add_text: "", global_exclude: true });

  const start = initial();
  let name = $state(start.name);
  let schedule = $state(start.schedule);
  let choice = $state<Choice>(start.choice);
  let custom = $state(start.custom);
  let oneFilesystem = $state(start.one_filesystem);
  let roots = $state<DraftRoot[]>(start.roots);
  let saving = $state(false);
  /** The view that was current when Save was pressed; the answer comes in a later one. */
  let sentView: ServerDatabasesView | null = null;
  let savedBase = 0;

  // A managed definition keeps its fields; a managed schedule its own.
  const locked = $derived(editing?.read_only ?? false);
  const scheduleLocked = $derived(editing?.schedule_read_only ?? false);
  const errors = $derived(databases.field_errors);
  const problem = (field: string) => errors.filter((p) => p.field === field).map((p) => p.problem).join("; ");

  /** The definition to send; an empty Published path follows the Scan path. */
  function spec(): ServerDatabaseSpec {
    const trimmed = schedule.trim();
    return {
      name: editing?.spec.name ?? name.trim(),
      transform: choice === "Custom" ? custom.trim() : idOf(choice),
      one_filesystem: oneFilesystem,
      schedule: trimmed === "" ? null : trimmed,
      roots: roots.map((r) => {
        const scan = r.scan_path.trim();
        const published = r.published_path.trim();
        // a pattern still in the add field is meant too
        const added = r.add_text.trim();
        const exclude = added === "" || r.exclude.includes(added) ? [...r.exclude] : [...r.exclude, added];
        return { scan_path: scan, published_path: published === "" ? scan : published, exclude, global_exclude: r.global_exclude };
      }),
    };
  }

  /** Tells the model what the form holds: it counts it as pending, and the footer's Save submits it. */
  function report(spec: ServerDatabaseSpec) {
    send({ ServerDatabaseFormEdited: { server, form: { replaces: editing !== null, spec } } });
  }
  // an untouched form is not reported: only what differs from what it opened with, and from then on every change
  let reported = untrack(() => JSON.stringify(spec()));
  $effect(() => {
    const now = JSON.stringify(spec());
    if (now === reported) return;
    reported = now;
    untrack(() => report(JSON.parse(now) as ServerDatabaseSpec));
  });

  function close() {
    send({ ServerDatabaseFormEdited: { server, form: null } });
    onclose();
  }

  // The model closed its form (saved, discarded, or empty when the footer's Save came).
  let had = untrack(() => databases.form != null);
  $effect(() => {
    const has = databases.form != null;
    if (had && !has) untrack(onclose);
    had = has;
  });

  function save(e: SubmitEvent) {
    e.preventDefault();
    if (saving) return;
    saving = true;
    sentView = databases;
    savedBase = databases.saved;
    report(spec());
    send(editing ? { ServerDatabaseReplaced: { server, spec: spec() } } : { ServerDatabaseCreated: { server, spec: spec() } });
  }

  // The form closes when the model counts a saved Database; a refusal keeps it open with the problems.
  $effect(() => {
    if (!saving || databases === sentView) return;
    // a poll's error can arrive during the save: the count says whether it went through
    if (databases.saved > savedBase) close();
    else if (databases.error !== null || databases.field_errors.length > 0) saving = false;
  });

  function addGlob(root: DraftRoot) {
    const glob = root.add_text.trim();
    if (glob === "") return;
    if (!root.exclude.includes(glob)) root.exclude.push(glob);
    root.add_text = "";
  }

  const known = $derived(new Set(["name", "schedule", "transform", ...roots.flatMap((_, i) => ["scan_path", "published_path", "exclude"].map((w) => `roots[${i}].${w}`))]));
  const rest = $derived(errors.filter((p) => !known.has(p.field)).map((p) => (p.field === "" ? p.problem : `${p.field}: ${p.problem}`)));
</script>

<form class="database-form" aria-label={editing ? t("ui-admin-db-edit", { name: editing.spec.name }) : t("ui-admin-db-new")} onsubmit={save}>
  <h4>{editing ? t("ui-admin-db-edit", { name: editing.spec.name }) : t("ui-admin-db-new")}</h4>
  <label>
    {t("ui-admin-db-name")}
    <input value={name} disabled={editing !== null} oninput={(e) => (name = e.currentTarget.value)} />
  </label>
  {#if problem("name")}<p class="query-error" role="alert">{problem("name")}</p>{/if}
  <label>
    {t("ui-admin-db-schedule")}
    <input value={schedule} placeholder="every 6h" disabled={scheduleLocked} oninput={(e) => (schedule = e.currentTarget.value)} />
  </label>
  <small class="muted">{t("settings-databases-schedule-help")}</small>
  {#if scheduleLocked && editing?.schedule_managed_reason}<small class="muted">{m(editing.schedule_managed_reason)}</small>{/if}
  {#if problem("schedule")}<p class="query-error" role="alert">{problem("schedule")}</p>{/if}
  <label>
    {t("ui-admin-db-transform")}
    <select disabled={locked} onchange={(e) => (choice = e.currentTarget.value as Choice)}>
      {#each presets as p (p.preset)}
        <option value={p.preset} selected={choice === p.preset}>{t(`ui-admin-db-transform-${p.preset}`)}</option>
      {/each}
    </select>
  </label>
  {#if choice === "Custom"}
    <label>
      {t("ui-admin-db-transform-id")}
      <input value={custom} placeholder="und-t-und-latn-d0-ascii" disabled={locked} oninput={(e) => (custom = e.currentTarget.value)} />
    </label>
  {/if}
  {#if problem("transform")}<p class="query-error" role="alert">{problem("transform")}</p>{/if}
  <label class="check">
    <input type="checkbox" checked={oneFilesystem} disabled={locked} onchange={(e) => (oneFilesystem = e.currentTarget.checked)} />
    {t("ui-admin-db-one-filesystem")}
  </label>
  {#each roots as root, r (r)}
    <fieldset class="root">
      <legend>{t("ui-admin-db-root", { number: r + 1 })}</legend>
      <label>
        {t("ui-admin-db-scan-path")}
        <input value={root.scan_path} placeholder="/srv/files" disabled={locked} oninput={(e) => (root.scan_path = e.currentTarget.value)} />
      </label>
      {#if problem(`roots[${r}].scan_path`)}<p class="query-error" role="alert">{problem(`roots[${r}].scan_path`)}</p>{/if}
      <label>
        {t("ui-admin-db-published-path")}
        <input value={root.published_path} disabled={locked} oninput={(e) => (root.published_path = e.currentTarget.value)} />
      </label>
      <small class="muted">{t("settings-databases-published-path-help")}</small>
      {#if problem(`roots[${r}].published_path`)}<p class="query-error" role="alert">{problem(`roots[${r}].published_path`)}</p>{/if}
      <label class="check">
        <input type="checkbox" checked={root.global_exclude} disabled={locked} onchange={(e) => (root.global_exclude = e.currentTarget.checked)} />
        {t("ui-admin-db-global-exclude")}
      </label>
      <ul class="admin-list" aria-label={t("ui-admin-db-excludes", { number: r + 1 })}>
        {#each root.exclude as glob, i (i)}
          <li>
            <input aria-label={t("ui-admin-db-exclude")} value={glob} disabled={locked} oninput={(e) => (root.exclude[i] = e.currentTarget.value)} />
            <button type="button" disabled={locked} onclick={() => root.exclude.splice(i, 1)}>{t("ui-settings-remove")}</button>
          </li>
        {/each}
      </ul>
      <label>
        {t("ui-admin-db-add-exclude")}
        <input
          value={root.add_text}
          placeholder="node_modules/"
          disabled={locked}
          oninput={(e) => (root.add_text = e.currentTarget.value)}
          onkeydown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              addGlob(root);
            }
          }}
        />
      </label>
      <button type="button" disabled={locked} onclick={() => addGlob(root)}>{t("ui-admin-db-add-exclude-button")}</button>
      <small class="muted">{t("settings-databases-exclude-help")}</small>
      {#if problem(`roots[${r}].exclude`)}<p class="query-error" role="alert">{problem(`roots[${r}].exclude`)}</p>{/if}
      <button type="button" disabled={locked} onclick={() => roots.splice(r, 1)}>{t("ui-admin-db-remove-root")}</button>
    </fieldset>
  {/each}
  <button type="button" disabled={locked} onclick={() => roots.push(emptyRoot())}>{t("ui-admin-db-add-root")}</button>
  {#if rest.length > 0}<p class="query-error" role="alert">{rest.join("\n")}</p>{/if}
  <div class="button-row">
    <button type="submit" class="accent" disabled={saving}>{t("ui-admin-db-save")}</button>
    <button type="button" onclick={close}>{t("ui-cancel")}</button>
  </div>
</form>
