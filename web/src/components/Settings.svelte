<script lang="ts">
  import { onMount, setContext, tick } from "svelte";
  import { ADMIN_RESPONSES, AdminResponses } from "../lib/admin-responses";
  import type { TunnelWatch } from "../lib/tunnel.svelte";
  import { SAVE_MARKS, SavedTracker } from "../lib/save-marks.svelte";
  import { formatDate } from "../lib/format";
  import AdminFolders from "./admin/AdminFolders.svelte";
  import AdminServer from "./admin/AdminServer.svelte";
  import FolderWizard from "./admin/FolderWizard.svelte";
  import CloseQuestion from "./CloseQuestion.svelte";
  import SaveMark from "./SaveMark.svelte";
  import InlineConfirm from "./InlineConfirm.svelte";
  import SearchLocallySettings from "./SearchLocallySettings.svelte";
  import WebLinks from "./WebLinks.svelte";
  import { m, page, t } from "../lib/i18n.svelte";
  import type { Language, ModelEvent, SettingsSection, SettingsViewState, ViewState, Theme, TransformPresetChoice } from "../lib/types";

  let {
    view,
    server,
    send: dispatch,
    notice = null,
    ondismiss = () => {},
    responses = new AdminResponses(),
    transformPresets = [],
    search = null,
    tunnel = null,
    marks = new SavedTracker(),
  }: {
    view: SettingsViewState;
    /** The Server whose Remap rules the dialog edits (the web app's own). */
    server: string;
    send: (e: ModelEvent) => void;
    notice?: string | null;
    ondismiss?: () => void;
    /** The host's Admin answers, for the Admin forms. */
    responses?: AdminResponses;
    /** The Transforms a Server Database can have (the model's own list). */
    transformPresets?: TransformPresetChoice[];
    /** The search window's model, for the "Search locally" section: its view and the way to send it events (the sidebar's own). */
    search?: { view: ViewState; send: (e: ModelEvent) => void } | null;
    /** The Tunnel's state, for the Admin's Server category. */
    tunnel?: TunnelWatch | null;
    /** The "✓ Saved" marks still to be shown (the host's). */
    marks?: SavedTracker;
  } = $props();
  setContext(SAVE_MARKS, { get tracker() { return marks; }, of: (id: string) => view.marks?.[id] });
  setContext(ADMIN_RESPONSES, { subscribe: (listener: Parameters<AdminResponses["subscribe"]>[0]) => responses.subscribe(listener) });

  const THEMES: Theme[] = ["System", "Light", "Dark"];
  const LANGUAGES: Language[] = ["en", "de"];

  const remap = $derived(view.remap.servers.find((s) => s.url === server));
  // The sections shown are those of the open category (the model's choice, `view.category`).
  const open = $derived(view.categories.find((c) => c.category === view.category && c.server === view.category_server));
  const has = (section: SettingsSection) => open?.sections.includes(section) ?? false;
  const titleId = $props.id();

  let dialog: HTMLElement | undefined = $state();
  /** A click closes only when it began on the backdrop too: a drag from a field ending there does not. */
  let downOnBackdrop = false;

  // Focus moves into the dialog and goes back to where it was when the dialog goes.
  onMount(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog?.focus();
    return () => {
      if (previous && previous.isConnected) previous.focus();
    };
  });

  const FOCUSABLE = "button, input, select, textarea, summary, a[href], [tabindex]:not([tabindex='-1'])";

  /** Whether the element is on screen: not hidden, and not inside a closed details (its summary is). */
  function rendered(el: HTMLElement): boolean {
    for (let n: HTMLElement | null = el; n && n !== dialog; n = n.parentElement) {
      if (n.hasAttribute("hidden") || n.hasAttribute("inert")) return false;
      const style = getComputedStyle(n);
      if (style.display === "none" || style.visibility === "hidden") return false;
      const parent: HTMLElement | null = n.parentElement;
      if (parent instanceof HTMLDetailsElement && !parent.open && !(n.tagName === "SUMMARY" && parent.querySelector(":scope > summary") === n)) return false;
    }
    return true;
  }

  // A field is committed when the focus leaves it, but the focus leaving for the close question is not the User
  // leaving the field: what it commits then is held, and sent when the field is left for real.
  // A new field that commits on change or blur must have its event listed here, else the question's focus commits it.
  const COMMITS = new Set(["HistoryLimitCommitted", "RemapRuleEdited", "WebLinkEdited", "AdminPublicUrlSet"]);
  const commits = (e: ModelEvent) => COMMITS.has(typeof e === "string" ? e : Object.keys(e)[0]!);
  let held: ModelEvent[] = [];
  /** Where the focus was when the close question came. */
  let asker: HTMLElement | null = null;
  $effect.pre(() => {
    if (view.close_question && !asker) {
      held = [];
      asker = document.activeElement as HTMLElement | null;
    } else if (!view.close_question) asker = null;
  });
  function send(e: ModelEvent) {
    if (view.close_question && commits(e)) held.push(e);
    else dispatch(e);
  }

  function answer(choice: "Save" | "Discard" | "KeepEditing") {
    const field = asker;
    const waiting = held;
    dispatch({ CloseQuestionAnswered: { answer: choice } });
    // after the view without the question: what was inert takes the focus again
    void tick().then(() => {
      // the window closed: the focus goes back to where it was before the window
      if (!dialog?.isConnected) return;
      // asked from the backdrop, the focus was on the page
      if (!field?.isConnected || !dialog.contains(field)) return dialog.focus();
      field.focus();
      if (choice !== "KeepEditing" || waiting.length === 0) return;
      // The browser raises "change" on leaving only for a text that differs from the one at the last "change": else
      // leaving the field sends what was held.
      const leave = () => {
        field.removeEventListener("change", changed);
        waiting.forEach(send);
      };
      const changed = () => field.removeEventListener("blur", leave);
      field.addEventListener("blur", leave, { once: true });
      field.addEventListener("change", changed, { once: true });
    });
  }

  const close = () => send("CloseRequested");
  const blocked = $derived(view.folder_wizard !== null || view.close_question !== null);

  // On the window: focus can be on the page (the button it was on went away) and the keys are still the dialog's.
  function keydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      // a confirmation or the sign-in link takes its own Escape (it prevents the default)
      if (e.defaultPrevented || e.isComposing || e.keyCode === 229 || (e.target as Element | null)?.closest(".modal-backdrop")) return;
      e.preventDefault();
      if (view.close_question) answer("KeepEditing");
      else close();
      return;
    }
    if (e.key !== "Tab" || !dialog) return;
    const items = [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => !el.hasAttribute("disabled") && rendered(el));
    if (items.length === 0) {
      e.preventDefault();
      return;
    }
    const first = items[0]!;
    const last = items[items.length - 1]!;
    const active = document.activeElement;
    if (!active || !dialog.contains(active)) {
      e.preventDefault();
      (e.shiftKey ? last : first).focus();
    } else if (e.shiftKey && (active === first || active === dialog)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && active === last) {
      e.preventDefault();
      first.focus();
    }
  }

  /** What a rule's fields hold: an edit not saved (typed, or refused), else the rule. */
  function ruleTexts(rule: { from: string; to: string; typed: { from: string; to: string } | null }) {
    return rule.typed ?? { from: rule.from, to: rule.to };
  }

  /** Tells the model what a rule's field holds: typed (nothing is stored), or done and to be stored. The error of a refused one is in its reserved line (the focus rule). */
  function ruleField(event: "RemapRuleTyped" | "RemapRuleEdited", index: number, field: "from" | "to", value: string) {
    const rule = remap?.rules[index];
    if (!rule) return;
    const texts = { ...ruleTexts(rule), [field]: value };
    send({ [event]: { server, index, from: texts.from, to: texts.to } });
  }

  function addRule(e: SubmitEvent) {
    e.preventDefault();
    if (remap) send({ RemapRuleAdded: { server, from: remap.new_from, to: remap.new_to } });
  }
</script>

<svelte:window onkeydown={keydown} />

<div class="settings-backdrop" role="presentation" onpointerdown={(e) => (downOnBackdrop = e.target === e.currentTarget)} onclick={(e) => { const outside = downOnBackdrop && e.target === e.currentTarget; downOnBackdrop = false; if (outside) close(); }}>
  <div class="settings-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId} tabindex="-1" bind:this={dialog}>
  <header class="settings-bar" inert={view.close_question !== null}>
    <h1 id={titleId}>{t("ui-settings")}</h1>
    <button type="button" aria-label={t("ui-close")} onclick={close}>×</button>
  </header>
  {#if notice}<p class="notice banner" role="alert">{notice} <button type="button" class="small" aria-label={t("ui-dismiss")} onclick={ondismiss}>×</button></p>{/if}
  <!-- the wizard or the close question over the dialog takes the keys and the focus: what is behind it is inert -->
  <div class="settings-body" inert={blocked}>
  <nav class="settings-categories" aria-label={t("ui-settings-categories")}>
    {#each view.categories as entry (entry.category + (entry.server ?? ""))}
      {@const current = entry === open}
      <button
        type="button"
        aria-current={current ? "true" : undefined}
        aria-labelledby={`${titleId}-${entry.category}-label`}
        aria-describedby={`${titleId}-${entry.category}-note`}
        onclick={() => send({ CategoryChosen: entry.category })}
      >
        <span id={`${titleId}-${entry.category}-label`}>{m(entry.label)}</span>
        <small id={`${titleId}-${entry.category}-note`} class="muted">{m(entry.note)}</small>
      </button>
    {/each}
  </nav>
  <div class="settings">
    {#if has("SignIn") && open}
      <section id="sign-in" aria-labelledby="sign-in-title">
        <h2 id="sign-in-title">{m(open.label)}</h2>
        <p class="muted">{m(open.note)}</p>
        <button type="button" onclick={() => send("SignInRequested")}>{t("ui-SignIn")}</button>
      </section>
    {/if}
    {#if has("WebLinks") && view.web_links && open}
      <WebLinks servers={view.web_links.servers} {send} title={t("ui-settings-web-links")} />
    {/if}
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
                  <input value={ruleTexts(rule).from} oninput={(e) => ruleField("RemapRuleTyped", index, "from", e.currentTarget.value)} onchange={(e) => ruleField("RemapRuleEdited", index, "from", e.currentTarget.value)} />
                </label>
                <span aria-hidden="true">→</span>
                <label>
                  <span class="sr-only">{t("ui-settings-remap-to")}</span>
                  <input value={ruleTexts(rule).to} oninput={(e) => ruleField("RemapRuleTyped", index, "to", e.currentTarget.value)} onchange={(e) => ruleField("RemapRuleEdited", index, "to", e.currentTarget.value)} />
                </label>
                <button type="button" aria-label={t("ui-settings-move-up")} disabled={index === 0} onclick={() => send({ RemapRuleMoved: { server, index, to_index: index - 1 } })}>↑</button>
                <button type="button" aria-label={t("ui-settings-move-down")} disabled={index === remap.rules.length - 1} onclick={() => send({ RemapRuleMoved: { server, index, to_index: index + 1 } })}>↓</button>
                <button type="button" aria-label={t("ui-settings-remove")} onclick={() => send({ RemapRuleRemoved: { server, index } })}>×</button>
                <SaveMark parts={["remap-rule", server, rule.from, rule.to]} />
                {#if rule.target_warning}<span class="warn">{m(rule.target_warning)}</span>{/if}
              </li>
            {/each}
          </ol>
          <form class="remap-add" onsubmit={addRule}>
            <label>{t("ui-settings-remap-from")} <input value={remap.new_from} placeholder="/srv/files" oninput={(e) => send({ RemapNewRuleEdited: { server, from: e.currentTarget.value, to: remap.new_to } })} /></label>
            <label>{t("ui-settings-remap-to")} <input value={remap.new_to} placeholder="/mnt/files" oninput={(e) => send({ RemapNewRuleEdited: { server, from: remap.new_from, to: e.currentTarget.value } })} /></label>
            <button type="submit" class="accent">{t("ui-settings-remap-add")}</button>
          </form>
          <!-- the room stays whether or not there is a line: an error that comes when a rule field loses the focus moves no button -->
          <div class="remap-status">{#if remap.error}<p class="query-error" role="alert">{m(remap.error)}</p>{/if}</div>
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
              <button type="button" class="accent" onclick={() => send({ RemapImportConfirmed: { server } })}>{t("ui-settings-remap-import-selected")}</button>
              <button type="button" onclick={() => send({ RemapImportCancelled: { server } })}>{t("ui-cancel")}</button>
            {/if}
          </div>
          <label class="remap-test">
            {t("ui-settings-remap-test")}
            <input value={remap.test_path} placeholder="/srv/files/report.pdf" oninput={(e) => send({ RemapTestPathEdited: { server, path: e.currentTarget.value } })} />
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
        <div class="marked">
        <label>
          {t("ui-settings-theme")}
          <select value={view.appearance.theme} onchange={(e) => send({ ThemeChosen: e.currentTarget.value })}>
            {#each THEMES as theme (theme)}
              <option value={theme} selected={theme === view.appearance.theme}>{t(`ui-settings-theme-${theme}`)}</option>
            {/each}
          </select>
        </label>
        <SaveMark parts={["theme"]} />
        </div>
        <div class="marked">
        <label>
          {t("ui-settings-language")}
          <select onchange={(e) => send({ LanguageChosen: e.currentTarget.value === "" ? null : e.currentTarget.value })}>
            <option value="" selected={view.appearance.language_from_os}>{t("ui-settings-language-browser")}</option>
            {#each LANGUAGES as language (language)}
              <option value={language} selected={!view.appearance.language_from_os && language === view.appearance.language}>{t(`ui-language-${language}`)}</option>
            {/each}
          </select>
        </label>
        <SaveMark parts={["language"]} />
        </div>
      </section>
    {/if}

    {#if has("History")}
      <section id="history" aria-labelledby="history-title">
        <h2 id="history-title">{t("ui-settings-history")}</h2>
        <div class="marked">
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
        <SaveMark parts={["history-limit"]} />
        </div>
        {#if view.history.limit_error}<p class="query-error" role="alert">{m(view.history.limit_error)}</p>{/if}
        {#if view.history.clear_pending}
          <InlineConfirm label={t("ui-settings-history-clear")} confirmLabel={t("ui-settings-history-clear")} onconfirm={() => send("HistoryClearConfirmed")} oncancel={() => send("HistoryClearCancelled")}>
            {t("ui-settings-history-clear-confirm")}
          </InlineConfirm>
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
        <ul class="tokens actions-end">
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
      <AdminServer admin={view.admin} {send} {tunnel} />
    {/if}

    {#if has("ServerDatabases") && view.admin}
      <AdminFolders admin={view.admin} {send} {transformPresets} />
    {/if}

    {#if has("SavedSearches")}
      <section id="saved-searches" aria-labelledby="saved-title">
        <h2 id="saved-title">{t("ui-AccountSavedSearches")}</h2>
        <!-- the base href makes "./" the app root, where the Saved searches are listed -->
        <a href="./" onclick={(e) => { e.preventDefault(); close(); }}>{t("ui-settings-saved-searches-link")}</a>
      </section>
    {/if}
  </div>
  </div>
  <!-- one place that speaks for every mark, so that several saves are one word -->
  <span class="sr-only save-announcer" aria-live="polite">{marks.announcement ? t(marks.announcement) : ""}</span>
  <footer class="settings-footer" inert={blocked}>
    <span class="muted" aria-live="polite">{view.footer.saving ? m(view.footer.saving) : ""}</span>
    <button type="button" class:accent={view.footer.button === "Save"} onclick={() => send("FooterPressed")}>{t(view.footer.button === "Save" ? "ui-settings-save" : "ui-close")}</button>
  </footer>
  {#if view.folder_wizard}<FolderWizard wizard={view.folder_wizard} {send} />{/if}
  {#if view.close_question}<CloseQuestion question={view.close_question.question} pending={view.close_question.pending} onanswer={answer} />{/if}
  </div>
</div>
