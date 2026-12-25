<script lang="ts">
  import { getContext, onMount, untrack } from "svelte";
  import { ADMIN_RESPONSES, type AdminResponses } from "../../lib/admin-responses";
  import { m, t } from "../../lib/i18n.svelte";
  import type { AccessEffect, AccessPrincipal, AccessPermission, AdminServerView, ModelEvent } from "../../lib/types";

  let { view, send }: { view: AdminServerView; send: (e: ModelEvent) => void } = $props();
  const server = $derived(view.server);
  const access = $derived(view.access);
  const readOnly = $derived(access.managed_reason !== null);

  const EFFECTS: AccessEffect[] = ["Allow", "Deny"];
  const PERMISSIONS: AccessPermission[] = ["Metadata", "Content"];

  // The rule form: what the Admin typed; the model checks it when it is sent. The model is told of every change (it
  // counts the form as pending), and gives it back when the form is drawn again.
  const held = untrack(() => view.access.form);
  let database = $state<string | null>(held?.database ?? null);
  let path = $state(held?.path ?? "");
  let ruleEffect = $state<AccessEffect>(held?.effect ?? "Allow");
  let permission = $state<AccessPermission>(held?.permission ?? "Metadata");
  let editing = $state<number | null>(held?.id ?? null);
  /** Whose rules the form belongs to: a User's name, or the Guest (a User may be called anything, so the Guest is its own kind). */
  let formWho = "";
  /** One string names a principal everywhere here: the picker's options, the form's owner and the selection. */
  const keyOf = (who: AccessPrincipal) => (who === "Guest" ? "guest" : `user:${who.User}`);
  const current = $derived(access.guest ? "guest" : access.user !== null ? `user:${access.user}` : "");
  // a form given back belongs to the one it was typed for, who is still chosen: the model drops it when that changes
  if (held) formWho = untrack(() => current);
  const editingWho = $derived(current !== "");
  const formDatabase = $derived(database ?? access.databases[0] ?? "");

  /** The Published paths of a Database's folders (its Roots), from the Admin's Database list. */
  const foldersOf = (name: string) => view.databases.databases.find((d) => d.spec.name === name)?.spec.roots.map((r) => r.published_path) ?? [];
  const samePath = (a: string, b: string) => a.replace(/\/+$/, "") === b.trim().replace(/\/+$/, "");
  /** The Subtree is one of the chosen Database's folders. */
  const folderPicked = $derived(path.trim() !== "" && foldersOf(formDatabase).some((f) => samePath(f, path)));

  function pick(value: string) {
    const at = value.indexOf("\u0000");
    if (at < 0) {
      // the whole Database: a folder picked before is let go, a typed Subtree stays
      if (folderPicked) path = "";
      database = value;
      return;
    }
    database = value.slice(0, at);
    path = value.slice(at + 1);
  }

  function report() {
    send({ AccessRuleFormEdited: { server, form: { id: editing, database: formDatabase, path, effect: ruleEffect, permission } } });
  }

  /** The choices too: left as they were they would be something to save. */
  function clearForm() {
    database = null;
    path = "";
    ruleEffect = "Allow";
    permission = "Metadata";
    editing = null;
  }

  function cancel() {
    clearForm();
    send({ AccessRuleFormEdited: { server, form: null } });
  }

  // The model closed its form (saved, discarded, or empty when the footer's Save came).
  let had = untrack(() => view.access.form != null);
  $effect(() => {
    const has = access.form != null;
    if (had && !has) untrack(clearForm);
    had = has;
  });

  // A form belongs to the User it was opened for; a rule that is gone is no longer edited.
  $effect(() => {
    if (current !== formWho) {
      formWho = current;
      clearForm();
    }
    if (editing !== null && !access.rules.some((r) => r.id === editing)) {
      editing = null;
      // else the model keeps a replacement of the rule, and the footer's Save sends it
      untrack(report);
    }
  });

  // An add or replacement the Server accepted empties the form; a refused or failed one keeps it.
  const responses = getContext<Pick<AdminResponses, "subscribe"> | undefined>(ADMIN_RESPONSES);
  onMount(() =>
    responses?.subscribe((r) => {
      const call = typeof r.call === "object" && "Access" in r.call ? r.call.Access : null;
      const rule = call !== null && typeof call === "object" ? ("AddRule" in call ? call.AddRule : "ReplaceRule" in call ? call.ReplaceRule : null) : null;
      if ("Ok" in r.result && r.server === server && rule !== null && current === keyOf(rule.who)) clearForm();
    }),
  );

  function choose(value: string) {
    const who = view.access_principals.find((p) => keyOf(p) === value);
    if (who === undefined) return;
    send(who === "Guest" ? { AccessGuestSelected: { server } } : { AccessUserSelected: { server, user: who.User } });
  }

  function submit(e: SubmitEvent) {
    e.preventDefault();
    const trimmed = path.trim();
    const rulePath = trimmed === "" ? null : trimmed;
    if (editing !== null) send({ AccessRuleReplaced: { server, id: editing, database: formDatabase, path: rulePath, effect: ruleEffect, permission } });
    else send({ AccessRuleAdded: { server, database: formDatabase, path: rulePath, effect: ruleEffect, permission } });
  }

  function edit(id: number) {
    const rule = access.rules.find((r) => r.id === id);
    if (!rule || readOnly) return;
    database = rule.database;
    path = rule.path ?? "";
    ruleEffect = rule.effect;
    permission = rule.permission;
    editing = id;
    report();
  }

  function use() {
    const picker = access.picker;
    if (!picker) return;
    path = picker.path;
    database = picker.database;
    report();
    send({ AccessPickerClosed: { server } });
  }

  const ruleText = (r: { database: string; path: string | null; effect: AccessEffect; permission: AccessPermission }) =>
    t(`ui-admin-rule-${r.effect === "Deny" ? "deny" : `allow-${r.permission === "Content" ? "content" : "metadata"}`}`, {
      place: r.path === null ? t("ui-admin-rule-whole", { database: r.database }) : `${r.database}: ${r.path}`,
    });
</script>

<section aria-labelledby={`access-title-${server}`}>
  <h3 id={`access-title-${server}`}>{t("ui-admin-access")}</h3>
  <label>
    {t("ui-admin-access-user")}
    <select onchange={(e) => choose(e.currentTarget.value)}>
      <option value="" selected={!editingWho}>{t("ui-admin-access-choose-user")}</option>
      {#each view.access_principals as who (keyOf(who))}
        <option value={keyOf(who)} selected={keyOf(who) === current}>{who === "Guest" ? t("ui-guest") : who.User}</option>
      {/each}
    </select>
  </label>
  {#if editingWho}
    <label>
      {t("ui-admin-access-database-filter")}
      <select onchange={(e) => send({ AccessDatabaseSelected: { server, database: e.currentTarget.value === "" ? null : e.currentTarget.value } })}>
        <option value="" selected={access.database === null}>{t("ui-admin-access-all-databases")}</option>
        {#each access.databases as name (name)}
          <option value={name} selected={name === access.database}>{name}</option>
        {/each}
      </select>
    </label>
  {/if}
  {#if access.error}<p class="query-error" role="alert">{m(access.error)}</p>{/if}
  {#if access.managed_reason}<p class="muted">{m(access.managed_reason)}</p>{/if}
  {#if access.overlap}<p class="muted">{t("ui-admin-access-deny-wins")}</p>{/if}
  {#if editingWho}
    <ul class="admin-list actions-end" aria-label={t("ui-admin-access-rules")}>
      {#each access.rules as rule (rule.id)}
        <li class:editing={editing === rule.id}>
          <span>{ruleText(rule)}</span>
          {#if rule.note}<small class="warn">{m(rule.note)}</small>{/if}
          <button type="button" disabled={readOnly} onclick={() => edit(rule.id)}>{t("ui-admin-rule-edit")}</button>
          <button type="button" disabled={readOnly} onclick={() => send({ AccessRuleRemoved: { server, id: rule.id } })}>{t("ui-settings-remove")}</button>
        </li>
      {:else}
        <li class="muted">{t("ui-admin-access-no-rules")}</li>
      {/each}
    </ul>

    <form class="rule-form" aria-label={editing === null ? t("ui-admin-rule-new") : t("ui-admin-rule-edit")} onsubmit={submit}>
      <label>
        {t("ui-admin-rule-database")}
        <!-- a Database, or one of its folders (Roots): picking a folder fills the Subtree with its Published path -->
        <select disabled={readOnly} onchange={(e) => { pick(e.currentTarget.value); report(); }}>
          {#each access.databases as name (name)}
            {@const folders = foldersOf(name)}
            {#if folders.length === 0}
              <option value={name} selected={name === formDatabase && !folderPicked}>{name}</option>
            {:else}
              <optgroup label={name}>
                <option value={name} selected={name === formDatabase && !folderPicked}>{t("ui-admin-rule-whole", { database: name })}</option>
                {#each folders as folder (folder)}
                  <option value={`${name}\u0000${folder}`} selected={name === formDatabase && folderPicked && samePath(folder, path)}>{folder}</option>
                {/each}
              </optgroup>
            {/if}
          {/each}
        </select>
      </label>
      <label>
        {t("ui-admin-rule-path")}
        <input disabled={readOnly} value={path} placeholder={t("ui-admin-rule-path-hint")} oninput={(e) => { path = e.currentTarget.value; report(); }} />
      </label>
      <button type="button" disabled={readOnly || formDatabase === ""} onclick={() => send({ AccessPickerOpened: { server, database: formDatabase } })}>{t("ui-admin-rule-browse")}</button>
      <label>
        {t("ui-admin-rule-effect")}
        <select disabled={readOnly} onchange={(e) => { ruleEffect = e.currentTarget.value as AccessEffect; report(); }}>
          {#each EFFECTS as value (value)}<option {value} selected={value === ruleEffect}>{t(`ui-admin-effect-${value}`)}</option>{/each}
        </select>
      </label>
      <label>
        {t("ui-admin-rule-permission")}
        <select disabled={readOnly} onchange={(e) => { permission = e.currentTarget.value as AccessPermission; report(); }}>
          {#each PERMISSIONS as value (value)}<option {value} selected={value === permission}>{t(`ui-admin-permission-${value}`)}</option>{/each}
        </select>
      </label>
      <button type="submit" class="accent" disabled={readOnly}>{editing === null ? t("ui-admin-rule-add") : t("ui-admin-rule-save")}</button>
      {#if editing !== null}<button type="button" onclick={cancel}>{t("ui-cancel")}</button>{/if}
    </form>

    {#if access.picker}
      {@const picker = access.picker}
      <div class="picker" role="group" aria-label={t("ui-admin-picker")}>
        <p><strong>{picker.database}</strong>: <code>{picker.path === "" ? "/" : picker.path}</code></p>
        <div class="picker-bar">
          <button type="button" disabled={picker.parent === null} onclick={() => picker.parent !== null && send({ AccessPickerEntered: { server, path: picker.parent } })}>{t("ui-admin-picker-up")}</button>
          <button type="button" onclick={use}>{t("ui-admin-picker-use")}</button>
          <button type="button" onclick={() => send({ AccessPickerClosed: { server } })}>{t("ui-admin-picker-close")}</button>
        </div>
        {#if picker.loading}<p class="muted" role="status">{t("ui-loading")}</p>{/if}
        {#if picker.error}<p class="query-error" role="alert">{m(picker.error)}</p>{/if}
        {#if picker.truncated}<p class="muted">{t("ui-admin-picker-truncated")}</p>{/if}
        <ul class="admin-list" aria-label={t("ui-admin-picker-folders")}>
          {#each picker.children as child (child.path)}
            <li><button type="button" class="link" onclick={() => send({ AccessPickerEntered: { server, path: child.path } })}>{child.name}</button></li>
          {/each}
        </ul>
      </div>
    {/if}

    <div class="preview-box">
      <button type="button" onclick={() => send({ AccessPreviewRequested: { server, database: access.database } })}>{t("ui-admin-preview", { name: access.guest ? t("ui-guest") : (access.user ?? "") })}</button>
      {#if access.preview_loading}<span class="muted" role="status">{t("ui-loading")}</span>{/if}
      {#if access.preview}
        <ul class="preview-tree" aria-label={t("ui-admin-preview-result")}>
          {#each access.preview as db (db.database)}
            <li>
              {t(`ui-admin-preview-${db.access}`, { database: db.database })}{#if db.entries !== null}{" "}<small>({t("ui-admin-preview-entries", { count: db.entries })})</small>{/if}
              {#if db.tree.length > 0}
                <ul>
                  {#each db.tree as node (node.path)}
                    <li class={`depth-${Math.min(node.depth, 8)}`}>
                      <code>{node.path}</code>
                      <small class:warn={node.kind === "Denied"}>{node.kind === "Denied" ? t("ui-admin-preview-denied") : t(`ui-admin-preview-allowed-${node.kind.Allowed}`)}</small>
                    </li>
                  {/each}
                </ul>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  {/if}
</section>
