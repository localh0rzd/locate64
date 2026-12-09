<script lang="ts">
  import { m, t } from "../lib/i18n.svelte";
  import type { ModelEvent, WebLinkListView, WebLinkScope, WebLinksServerView } from "../lib/types";

  let { servers, send, title }: { servers: WebLinksServerView[]; send: (e: ModelEvent) => void; title: string } = $props();

  const titleId = $props.id();

  /** The add form's fields, per list. */
  let drafts = $state<Record<string, { prefix: string; url: string }>>({});
  const key = (server: string, scope: WebLinkScope) => `${server}\u0000${scope}`;
  const draft = (server: string, scope: WebLinkScope) => drafts[key(server, scope)] ?? { prefix: "", url: "" };
  const setDraft = (server: string, scope: WebLinkScope, change: Partial<{ prefix: string; url: string }>) =>
    (drafts[key(server, scope)] = { ...draft(server, scope), ...change });

  function add(e: SubmitEvent, server: string, scope: WebLinkScope) {
    e.preventDefault();
    const d = draft(server, scope);
    if (d.prefix === "" && d.url === "") return;
    send({ WebLinkAdded: { server, scope, prefix: d.prefix, url: d.url } });
    setDraft(server, scope, { prefix: "", url: "" });
  }

  /** Svelte action: the field takes the keyboard focus when `on` becomes true (the row "Add a web link for me…" added). */
  function focusWhen(node: HTMLInputElement, on: boolean) {
    if (on) node.focus();
    return {
      update(next: boolean) {
        if (next && !on) node.focus();
        on = next;
      },
    };
  }

  function matchedText(server: WebLinksServerView): string {
    const matched = server.test?.matched;
    return matched ? t(matched.scope === "Admin" ? "ui-settings-web-links-matched-admin" : "ui-settings-web-links-matched-own", { n: matched.index + 1 }) : "";
  }

  function listTitle(scope: WebLinkScope, list: WebLinkListView): string {
    if (scope === "Own") return t("ui-settings-web-links-own");
    return t(list.editable ? "ui-settings-web-links-admin" : "ui-settings-web-links-admin-readonly");
  }
</script>

<section id="web-links" aria-labelledby={`${titleId}-title`}>
  <h2 id={`${titleId}-title`}>{title}</h2>
  {#each servers as server (server.url)}
    {#if server.loading}<p class="muted" role="status">{t("ui-loading")}</p>{/if}
    {#if server.load_error}
      <p class="query-error" role="alert">{m(server.load_error)}</p>
      <button type="button" onclick={() => send({ WebLinksReloadRequested: { server: server.url } })}>{t("ui-retry")}</button>
    {:else if !server.loading}
      {#each [["Admin", server.admin], ["Own", server.own]] as const as [scope, list] (scope)}
        <div class="web-links-list" role="group" aria-label={listTitle(scope, list)}>
          <h3>{listTitle(scope, list)}</h3>
          <ul class="web-links">
            {#each list.rows as row, index (index)}
              <li class:matched={server.test?.matched?.scope === scope && server.test.matched.index === index}>
                <label>
                  <span class="sr-only">{t("ui-settings-web-links-prefix")}</span>
                  <input
                    value={row.prefix}
                    readonly={!list.editable}
                    aria-invalid={row.prefix_error ? "true" : undefined}
                    oninput={(e) => send({ WebLinkEdited: { server: server.url, scope, index, prefix: e.currentTarget.value, url: row.url } })}
                  />
                </label>
                <label>
                  <span class="sr-only">{t("ui-settings-web-links-url")}</span>
                  <input
                    value={row.url}
                    readonly={!list.editable}
                    aria-invalid={row.url_error ? "true" : undefined}
                    use:focusWhen={scope === "Own" && server.focused_own_row === index}
                    oninput={(e) => send({ WebLinkEdited: { server: server.url, scope, index, prefix: row.prefix, url: e.currentTarget.value } })}
                  />
                </label>
                {#if list.editable}
                  <button type="button" aria-label={t("ui-settings-remove")} onclick={() => send({ WebLinkRemoved: { server: server.url, scope, index } })}>×</button>
                {/if}
                {#if row.prefix_error}<small class="query-error">{m(row.prefix_error)}</small>{/if}
                {#if row.url_error}<small class="query-error">{m(row.url_error)}</small>{/if}
              </li>
            {:else}
              <li class="muted">{t("ui-settings-web-links-none")}</li>
            {/each}
          </ul>
          {#if list.editable}
            <form class="web-links-add" onsubmit={(e) => add(e, server.url, scope)}>
              <label>
                <span class="sr-only">{t("ui-settings-web-links-new-prefix")}</span>
                <input placeholder="/media" value={draft(server.url, scope).prefix} oninput={(e) => setDraft(server.url, scope, { prefix: e.currentTarget.value })} />
              </label>
              <label>
                <span class="sr-only">{t("ui-settings-web-links-new-url")}</span>
                <input placeholder="https://files.example/media" value={draft(server.url, scope).url} oninput={(e) => setDraft(server.url, scope, { url: e.currentTarget.value })} />
              </label>
              <button type="submit">{t("ui-settings-web-links-add")}</button>
            </form>
            <button type="button" disabled={!list.can_save} onclick={() => send({ WebLinksSaveRequested: { server: server.url, scope } })}>
              {list.saving ? t("ui-settings-web-links-saving") : t("ui-settings-web-links-save")}
            </button>
            {#if list.error}<p class="query-error" role="alert">{m(list.error)}</p>{/if}
          {/if}
        </div>
      {/each}
      <label class="web-links-test">
        {t("ui-settings-web-links-test")}
        <input value={server.test_path} placeholder="/media/pics/photo.jpg" oninput={(e) => send({ WebLinkTestPathEdited: { server: server.url, path: e.currentTarget.value } })} />
      </label>
      {#if server.test}
        <p role="status">
          {#if server.test.url}<code>{server.test.url}</code>{:else}{t("ui-settings-web-links-no-match")}{/if}
          {#if matchedText(server)}<small class="muted">{matchedText(server)}</small>{/if}
        </p>
      {/if}
    {/if}
  {/each}
</section>
