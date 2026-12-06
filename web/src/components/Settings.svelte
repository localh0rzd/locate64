<script lang="ts">
  import { setContext, tick } from "svelte";
  import { ADMIN_RESPONSES, AdminResponses } from "../lib/admin-responses";
  import { formatDate } from "../lib/format";
  import Admin from "./admin/Admin.svelte";
  import SearchLocallySettings from "./SearchLocallySettings.svelte";
  import { m, page, t } from "../lib/i18n.svelte";
  import type { Language, ModelEvent, SettingsViewState, ViewState, Theme, TransformPresetChoice } from "../lib/types";

  let {
    view,
    server,
    send,
    onback,
    onsignin = () => {},
    focusSection = null,
    notice = null,
    ondismiss = () => {},
    responses = new AdminResponses(),
    transformPresets = [],
    search = null,
  }: {
    view: SettingsViewState;
    /** The Server whose Remap rules the page edits (the web app's own). */
    server: string;
    send: (e: ModelEvent) => void;
    onback: () => void;
    /** The Guest chose "Sign in to see more". */
    onsignin?: () => void;
    /** The section the page opens at (from the User menu). */
    focusSection?: string | null;
    notice?: string | null;
    ondismiss?: () => void;
    /** The host's Admin answers, for the Admin forms. */
    responses?: AdminResponses;
    /** The Transforms a Server Database can have (the model's own list). */
    transformPresets?: TransformPresetChoice[];
    /** The search window's model, for the "Search locally" section: its view and the way to send it events (the sidebar's own). */
    search?: { view: ViewState; send: (e: ModelEvent) => void } | null;
  } = $props();
  setContext(ADMIN_RESPONSES, { subscribe: (listener: Parameters<AdminResponses["subscribe"]>[0]) => responses.subscribe(listener) });

  const THEMES: Theme[] = ["System", "Light", "Dark"];
  const LANGUAGES: Language[] = ["en", "de"];

  const remap = $derived(view.remap.servers.find((s) => s.url === server));
  const has = (section: string) => (view.sections as string[]).includes(section);

  $effect(() => {
    if (focusSection) document.getElementById(focusSection)?.scrollIntoView?.();
  });

  /** Sends the edit of a rule's field, then shows what the model holds: a refused edit leaves the typed text in the box otherwise. */
  async function editRule(input: HTMLInputElement, index: number, field: "from" | "to", value: string) {
    const rule = remap?.rules[index];
    if (!rule) return;
    send({ RemapRuleEdited: { server, index, from: field === "from" ? value : rule.from, to: field === "to" ? value : rule.to } });
    await tick();
    const current = remap?.rules[index];
    if (current) input.value = current[field];
  }

  function addRule(e: SubmitEvent) {
    e.preventDefault();
    if (remap) send({ RemapRuleAdded: { server, from: remap.new_from, to: remap.new_to } });
  }
</script>

<div class="settings-page">
  <header class="app-header">
    <button type="button" onclick={onback}>← {t("ui-settings-back")}</button>
    <h1>{t("ui-settings")}</h1>
  </header>
  {#if notice}<p class="notice banner" role="alert">{notice} <button type="button" class="small" aria-label={t("ui-dismiss")} onclick={ondismiss}>×</button></p>{/if}
  <main class="settings">
    {#if has("Remap")}
      <section id="remap" aria-labelledby="remap-title">
        <h2 id="remap-title">{t("ui-settings-remap")}</h2>
        <p class="muted">{m(view.remap.first_match_wins)}</p>
        {#if remap}
          <ol class="remap-rules">
            {#each remap.rules as rule, index (index)}
              <li>
                <label>
                  <span class="sr-only">{t("ui-settings-remap-from")}</span>
                  <input value={rule.from} onchange={(e) => editRule(e.currentTarget, index, "from", e.currentTarget.value)} />
                </label>
                <span aria-hidden="true">→</span>
                <label>
                  <span class="sr-only">{t("ui-settings-remap-to")}</span>
                  <input value={rule.to} onchange={(e) => editRule(e.currentTarget, index, "to", e.currentTarget.value)} />
                </label>
                <button type="button" aria-label={t("ui-settings-move-up")} disabled={index === 0} onclick={() => send({ RemapRuleMoved: { server, index, to_index: index - 1 } })}>↑</button>
                <button type="button" aria-label={t("ui-settings-move-down")} disabled={index === remap.rules.length - 1} onclick={() => send({ RemapRuleMoved: { server, index, to_index: index + 1 } })}>↓</button>
                <button type="button" aria-label={t("ui-settings-remove")} onclick={() => send({ RemapRuleRemoved: { server, index } })}>×</button>
                {#if rule.target_warning}<span class="warn">{m(rule.target_warning)}</span>{/if}
              </li>
            {/each}
          </ol>
          <form class="remap-add" onsubmit={addRule}>
            <label>{t("ui-settings-remap-from")} <input value={remap.new_from} oninput={(e) => send({ RemapNewRuleEdited: { server, from: e.currentTarget.value, to: remap.new_to } })} /></label>
            <label>{t("ui-settings-remap-to")} <input value={remap.new_to} oninput={(e) => send({ RemapNewRuleEdited: { server, from: remap.new_from, to: e.currentTarget.value } })} /></label>
            <button type="submit">{t("ui-settings-remap-add")}</button>
          </form>
          {#if remap.error}<p class="query-error" role="alert">{m(remap.error)}</p>{/if}
          <div class="remap-import" role="group" aria-label={t("ui-settings-remap-import")}>
            <button type="button" disabled={!remap.import_enabled} onclick={() => send({ RemapImportRequested: { server } })}>{t("ui-settings-remap-import")}</button>
            {#if remap.import_fetching}<span class="muted" role="status">{t("ui-loading")}</span>{/if}
            {#if remap.import_error}<p class="query-error" role="alert">{m(remap.import_error)}</p>{/if}
            {#if remap.import}
              <ul class="admin-list" aria-label={t("ui-settings-remap-suggestions")}>
                {#each remap.import as suggestion, index (index)}
                  <li>
                    <label class="check">
                      <input type="checkbox" checked={suggestion.selected} disabled={suggestion.already_present} onchange={() => send({ RemapSuggestionToggled: { server, index } })} />
                      <code>{suggestion.from}</code> → <code>{suggestion.to}</code>
                    </label>
                    {#if suggestion.already_present}<small class="muted">{t("ui-settings-remap-present")}</small>{/if}
                  </li>
                {:else}
                  <li class="muted">{t("ui-settings-remap-no-suggestions")}</li>
                {/each}
              </ul>
              <button type="button" onclick={() => send({ RemapImportConfirmed: { server } })}>{t("ui-settings-remap-import-selected")}</button>
              <button type="button" onclick={() => send({ RemapImportCancelled: { server } })}>{t("ui-cancel")}</button>
            {/if}
          </div>
          <label class="remap-test">
            {t("ui-settings-remap-test")}
            <input value={remap.test_path} oninput={(e) => send({ RemapTestPathEdited: { server, path: e.currentTarget.value } })} />
          </label>
          {#if remap.test}
            <p role="status">{remap.test.matched === null ? t("ui-settings-remap-no-match") : `#${remap.test.matched + 1}`}: <code>{remap.test.result}</code></p>
          {/if}
        {/if}
      </section>
    {/if}

    {#if has("Appearance")}
      <section id="appearance" aria-labelledby="appearance-title">
        <h2 id="appearance-title">{t("ui-settings-appearance")}</h2>
        <label>
          {t("ui-settings-theme")}
          <select value={view.appearance.theme} onchange={(e) => send({ ThemeChosen: e.currentTarget.value })}>
            {#each THEMES as theme (theme)}
              <option value={theme} selected={theme === view.appearance.theme}>{t(`ui-settings-theme-${theme}`)}</option>
            {/each}
          </select>
        </label>
        <label>
          {t("ui-settings-language")}
          <select onchange={(e) => send({ LanguageChosen: e.currentTarget.value === "" ? null : e.currentTarget.value })}>
            <option value="" selected={view.appearance.language_from_os}>{t("ui-settings-language-browser")}</option>
            {#each LANGUAGES as language (language)}
              <option value={language} selected={!view.appearance.language_from_os && language === view.appearance.language}>{t(`ui-language-${language}`)}</option>
            {/each}
          </select>
        </label>
      </section>
    {/if}

    {#if has("History")}
      <section id="history" aria-labelledby="history-title">
        <h2 id="history-title">{t("ui-settings-history")}</h2>
        <label>
          {t("ui-settings-history-limit")}
          <input
            inputmode="numeric"
            value={view.history.limit_text}
            oninput={(e) => send({ HistoryLimitEdited: e.currentTarget.value })}
            onchange={() => send("HistoryLimitCommitted")}
            onkeydown={(e) => e.key === "Enter" && send("HistoryLimitCommitted")}
          />
        </label>
        {#if view.history.limit_error}<p class="query-error" role="alert">{m(view.history.limit_error)}</p>{/if}
        {#if view.history.clear_pending}
          <div role="alertdialog" aria-label={t("ui-settings-history-clear")}>
            {t("ui-settings-history-clear-confirm")}
            <button type="button" onclick={() => send("HistoryClearConfirmed")}>{t("ui-settings-history-clear")}</button>
            <button type="button" onclick={() => send("HistoryClearCancelled")}>{t("ui-cancel")}</button>
          </div>
        {:else}
          <button type="button" onclick={() => send("HistoryClearRequested")}>{t("ui-settings-history-clear")}</button>
        {/if}
      </section>
    {/if}

    {#if has("SearchLocally") && search}
      <SearchLocallySettings view={search.view} send={search.send} />
    {/if}

    {#if has("ApiTokens") && view.own_tokens}
      {@const tokens = view.own_tokens}
      <section id="api-tokens" aria-labelledby="tokens-title">
        <h2 id="tokens-title">{t("ui-ApiTokens")}</h2>
        {#if tokens.error}<p class="query-error" role="alert">{m(tokens.error)}</p>{/if}
        {#if tokens.loading}<p class="muted" role="status">{t("ui-loading")}</p>{/if}
        <ul class="tokens">
          {#each tokens.tokens as token (token.id)}
            <li>
              <strong>{token.name}</strong>
              <small>{formatDate(page.language, token.created)}</small>
              <button type="button" disabled={tokens.revoking.includes(token.id)} onclick={() => send({ OwnTokenRevokeRequested: { id: token.id } })}>{t("ui-settings-token-revoke")}</button>
            </li>
          {:else}
            {#if !tokens.loading}<li class="muted">{t("ui-settings-tokens-none")}</li>{/if}
          {/each}
        </ul>
        <button type="button" onclick={() => send("OwnTokensReloadRequested")}>{t("ui-settings-tokens-reload")}</button>
      </section>
    {/if}

    {#if has("OwnRules") && view.own_rules}
      {@const own = view.own_rules}
      <section id="own-rules" aria-labelledby="own-rules-title">
        <h2 id="own-rules-title">{m(own.title)}</h2>
        <p class="muted">{m(own.admin_note)}</p>
        {#if own.error}<p class="query-error" role="alert">{m(own.error)}</p>{/if}
        {#if own.loading}<p class="muted" role="status">{t("ui-loading")}</p>{/if}
        <ul class="own-rules" aria-label={m(own.title)}>
          {#each own.rows as row (row.database + "\u0000" + row.path)}
            <li>
              <strong>{row.database}</strong>
              <code>{row.path}</code>
              <span class="pill" data-permission={row.permission}>{m(row.label)}</span>
            </li>
          {:else}
            {#if !own.loading}<li class="muted">{t("ui-settings-own-rules-none")}</li>{/if}
          {/each}
        </ul>
        <button type="button" onclick={() => send("OwnRulesReloadRequested")}>{t("ui-reload")}</button>
        {#if own.sign_in}<button type="button" onclick={() => send("SignInRequested")}>{t("ui-settings-own-rules-sign-in")}</button>{/if}
      </section>
    {/if}

    {#if has("Admin") && view.admin}
      <Admin admin={view.admin} {send} {transformPresets} />
    {/if}

    {#if has("SavedSearches")}
      <section id="saved-searches" aria-labelledby="saved-title">
        <h2 id="saved-title">{t("ui-AccountSavedSearches")}</h2>
        <!-- the base href makes "./" the app root, where the Saved searches are listed -->
        <a href="./" onclick={(e) => { e.preventDefault(); onback(); }}>{t("ui-settings-saved-searches-link")}</a>
      </section>
    {/if}
  </main>
</div>
