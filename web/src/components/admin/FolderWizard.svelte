<script lang="ts">
  import { onMount } from "svelte";
  import { m, t } from "../../lib/i18n.svelte";
  import type { FolderWizardStep, FolderWizardView, ModelEvent } from "../../lib/types";

  /**
   * The add-folder wizard (Folder, Where it shows, What to skip, Web link), laid over the Settings dialog. The model
   * decides the step, what is valid and what every message says; this only draws it and sends what the Admin does.
   */
  let { wizard, send }: { wizard: FolderWizardView; send: (e: ModelEvent) => void } = $props();

  const STEPS: { step: FolderWizardStep; label: string }[] = [
    { step: "Folder", label: "ui-wizard-step-folder" },
    { step: "WhereItShows", label: "ui-wizard-step-where" },
    { step: "WhatToSkip", label: "ui-wizard-step-skip" },
    { step: "WebLink", label: "ui-wizard-step-web-link" },
  ];
  const last = STEPS.length - 1;
  const index = $derived(STEPS.findIndex((s) => s.step === wizard.step));
  const titleId = $props.id();
  const NEW = "\u0000new";

  const folder = $derived(wizard.folder);
  const where = $derived(wizard.where_it_shows);
  const skip = $derived(wizard.what_to_skip);
  const link = $derived(wizard.web_link);
  // why Next or Finish waits; the Folder step's own error already says it above the list
  const reason = $derived.by(() => {
    const blocked = wizard.next_blocked ?? wizard.finish_blocked;
    return blocked && blocked.id !== wizard.folder.error?.id ? blocked : null;
  });
  const source = $derived(typeof where.source === "object" ? where.source.Existing : NEW);

  let box: HTMLElement | undefined = $state();
  onMount(() => {
    box?.focus();
  });

  function key(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    // the wizard's own Escape: the Settings dialog behind it stays
    e.preventDefault();
    e.stopPropagation();
    send("FolderWizardClosed");
  }

  function chooseSource(value: string) {
    send({ FolderWizardSourceChosen: { source: value === NEW ? "New" : { Existing: value } } });
  }

  const notes = (e: { symlink: boolean; hidden: boolean }) =>
    [e.symlink ? t("ui-wizard-entry-symlink") : "", e.hidden ? t("ui-wizard-entry-hidden") : ""].filter(Boolean).join(", ");

  let pathField: HTMLInputElement | undefined = $state();
  let patternField: HTMLInputElement | undefined = $state();
</script>

<div class="modal-backdrop" role="presentation">
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions: Escape closes the wizard, as in any dialog -->
  <div class="modal wizard" role="dialog" aria-modal="true" aria-labelledby={titleId} tabindex="-1" bind:this={box} onkeydown={key}>
    <div class="wizard-head">
      <h3 id={titleId}>{t(wizard.editing ? "ui-wizard-title-edit" : "ui-wizard-title-add")}</h3>
      <small class="muted">{wizard.server}</small>
    </div>
    <ol class="wizard-steps" aria-label={t("ui-wizard-steps")}>
      {#each STEPS as s, i (s.step)}
        <li aria-current={i === index ? "step" : undefined} class:current={i === index}>{i + 1}. {t(s.label)}</li>
      {/each}
    </ol>

    <div class="wizard-body">
      {#if wizard.step === "Folder"}
        <nav class="crumbs" aria-label={t("ui-wizard-folders")}>
          {#each folder.breadcrumbs as crumb, i (crumb.path)}
            {#if i > 1}<span class="sep" aria-hidden="true">/</span>{/if}
            <button type="button" onclick={() => send({ FolderWizardBrowseRequested: { path: crumb.path } })}>{crumb.name}</button>
          {/each}
        </nav>
        <form
          class="inline-form"
          onsubmit={(e) => {
            e.preventDefault();
            if (pathField) send({ FolderWizardBrowseRequested: { path: pathField.value } });
          }}
        >
          <label>
            {t("ui-wizard-path")}
            <input bind:this={pathField} value={folder.path ?? ""} />
          </label>
          <button type="submit">{t("ui-wizard-go")}</button>
          <button type="button" disabled={folder.parent === null} onclick={() => send("FolderWizardUpRequested")}>{t("ui-wizard-up")}</button>
        </form>
        {#if folder.loading}<p class="muted" role="status">{t("ui-loading")}</p>{/if}
        {#if folder.error}<p class="query-error" role="alert">{m(folder.error)}</p>{/if}
        <ul class="folder-list entries">
          {#each folder.entries as entry (entry.name)}
            <li>
              <button type="button" onclick={() => send({ FolderWizardEntered: { name: entry.name } })}>{entry.name}</button>
              {#if notes(entry)}<small class="muted">{notes(entry)}</small>{/if}
            </li>
          {/each}
        </ul>
        {#if folder.truncated}<p class="warn">{t("ui-wizard-truncated")}</p>{/if}
        {#if folder.server_error}<p class="query-error" role="alert">{m(folder.server_error)}</p>{/if}
      {:else if wizard.step === "WhereItShows"}
        <label>
          {t("ui-wizard-database")}
          <select disabled={where.source_locked} value={source} onchange={(e) => chooseSource(e.currentTarget.value)}>
            {#each where.databases as name (name)}
              <option value={name} selected={name === source}>{name}</option>
            {/each}
            <option value={NEW} selected={source === NEW}>{t("ui-wizard-new-database")}</option>
          </select>
        </label>
        {#if source === NEW && !where.source_locked}
          <label>
            {t("ui-wizard-new-name")}
            <input value={where.new_name} oninput={(e) => send({ FolderWizardNewDatabaseNamed: { name: e.currentTarget.value } })} />
          </label>
        {/if}
        {#if where.new_name_error}<p class="query-error" role="alert">{m(where.new_name_error)}</p>{/if}
        <label>
          {t("ui-wizard-shown-as")}
          <input value={where.published} oninput={(e) => send({ FolderWizardPublishedEdited: { path: e.currentTarget.value } })} />
        </label>
        {#if where.published_error}<p class="query-error" role="alert">{m(where.published_error)}</p>{/if}
        {#if where.example_hit}<p class="muted"><code>{where.example_hit}</code></p>{/if}
        {#if where.server_error}<p class="query-error" role="alert">{m(where.server_error)}</p>{/if}
      {:else if wizard.step === "WhatToSkip"}
        <div class="presets">
          {#each skip.presets as p (p.preset)}
            {@const id = `ui-wizard-preset-${p.preset === "NodeModules" ? "node-modules" : p.preset.toLowerCase()}`}
            <label class="check"><input type="checkbox" checked={p.on} onchange={() => send({ FolderWizardPresetToggled: { preset: p.preset } })} />{t(id)}</label>
          {/each}
        </div>
        <ul class="folder-list">
          {#each skip.patterns as pattern, i (i)}
            <li>
              <code>{pattern}</code>
              <button type="button" aria-label={`${t("ui-wizard-remove")} ${pattern}`} onclick={() => send({ FolderWizardPatternRemoved: { index: i } })}>{t("ui-wizard-remove")}</button>
            </li>
          {/each}
        </ul>
        <form
          class="inline-form"
          onsubmit={(e) => {
            e.preventDefault();
            if (patternField) send({ FolderWizardPatternAdded: { pattern: patternField.value } });
          }}
        >
          <input
            bind:this={patternField}
            aria-label={t("ui-wizard-pattern")}
            placeholder={t("ui-wizard-pattern")}
            value={skip.add_text}
            oninput={(e) => send({ FolderWizardPatternTextEdited: { text: e.currentTarget.value } })}
          />
          <button type="submit">{t("ui-wizard-add-pattern")}</button>
        </form>
        {#if skip.add_error}<p class="query-error" role="alert">{m(skip.add_error)}</p>{/if}
        {#if skip.sample_total > 0}<p class="muted">{t("ui-wizard-sample-skipped", { count: skip.sample_total })}</p>{/if}
        <ul class="folder-list muted">
          {#each skip.sample as name (name)}<li>{name}</li>{/each}
        </ul>
        {#if skip.server_error}<p class="query-error" role="alert">{m(skip.server_error)}</p>{/if}
      {:else}
        <label>
          {t("ui-wizard-path")}
          <input value={link.prefix} placeholder="/path/prefix" oninput={(e) => send({ FolderWizardWebLinkPrefixEdited: { prefix: e.currentTarget.value } })} />
        </label>
        {#if link.prefix_error}<p class="query-error" role="alert">{m(link.prefix_error)}</p>{/if}
        <label>
          {t("ui-wizard-address")}
          <input value={link.url} placeholder="https://files.example/" oninput={(e) => send({ FolderWizardWebLinkUrlEdited: { url: e.currentTarget.value } })} />
        </label>
        {#if link.url_error}<p class="query-error" role="alert">{m(link.url_error)}</p>{/if}
        {#if link.replaces}<p class="muted">{t("ui-wizard-link-replaces")}</p>{/if}
        {#if link.server_error}<p class="query-error" role="alert">{m(link.server_error)}</p>{/if}
      {/if}
    </div>

    {#if wizard.error}<p class="query-error" role="alert">{m(wizard.error)}</p>{/if}
    {#if reason}<p class="warn" role="status">{m(reason)}</p>{/if}
    <div class="modal-buttons">
      <button type="button" onclick={() => send("FolderWizardClosed")}>{t("ui-cancel")}</button>
      <button type="button" disabled={!wizard.can_back || wizard.finishing} onclick={() => send("FolderWizardBack")}>{t("ui-wizard-back")}</button>
      {#if index < last}
        <button type="button" disabled={!wizard.can_next} onclick={() => send("FolderWizardNext")}>{t("ui-wizard-next")}</button>
      {:else}
        <button type="button" disabled={!wizard.can_finish || wizard.finishing} onclick={() => send("FolderWizardFinish")}>{wizard.finishing ? t("ui-wizard-saving") : t("ui-wizard-finish")}</button>
      {/if}
    </div>
  </div>
</div>
