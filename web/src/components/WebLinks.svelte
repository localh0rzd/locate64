<script lang="ts">
  import { getContext } from "svelte";
  import { m, t } from "../lib/i18n.svelte";
  import { SAVE_MARKS, type SaveMarksContext } from "../lib/save-marks.svelte";
  import InlineConfirm from "./InlineConfirm.svelte";
  import SaveMark from "./SaveMark.svelte";
  import type { ModelEvent, WebLinkListView, WebLinkRowView, WebLinkScope, WebLinksServerView, WebLinkText } from "../lib/types";

  let { servers, send, title }: { servers: WebLinksServerView[]; send: (e: ModelEvent) => void; title: string } = $props();

  const titleId = $props.id();
  const marks = getContext<SaveMarksContext | undefined>(SAVE_MARKS);
  const scopeId = (scope: WebLinkScope) => (scope === "Admin" ? "admin" : "own");
  /** A store is on its way that no row says it is in (a removal): the list's line says it. */
  function listSaving(url: string, scope: WebLinkScope, list: WebLinkListView): boolean {
    const saving = (...parts: (string | number)[]) => marks?.of(parts.join("\n"))?.state === "saving";
    return saving("web-links", url, scopeId(scope)) && !list.rows.some((row) => saving("web-link", url, scopeId(scope), row.id));
  }

  /** A row's field was typed into (nothing is stored), or is done and its list is to be stored. */
  /** Enter, unless the input method is taking it to finish its composition. */
  const entered = (e: KeyboardEvent) => e.key === "Enter" && !e.isComposing && e.keyCode !== 229;

  function row(event: "WebLinkTyped" | "WebLinkEdited", server: string, scope: WebLinkScope, link: WebLinkRowView, change: Partial<WebLinkText>) {
    const { id, prefix, url } = { ...link, ...change };
    send({ [event]: { server, scope, id, prefix, url } } as ModelEvent);
  }

  function typeNew(server: string, scope: WebLinkScope, list: WebLinkListView, change: Partial<WebLinkText>) {
    send({ WebLinkNewTyped: { server, scope, ...list.new, ...change } });
  }

  function add(e: SubmitEvent, server: string, scope: WebLinkScope, list: WebLinkListView) {
    e.preventDefault();
    if (list.new.prefix === "" && list.new.url === "") return;
    send({ WebLinkAdded: { server, scope, ...list.new } });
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
            {#each list.rows as link, index (link.id)}
              <li class:matched={server.test?.matched?.scope === scope && server.test.matched.index === index}>
                <label>
                  <span class="sr-only">{t("ui-settings-web-links-prefix")}</span>
                  <input
                    value={link.prefix}
                    readonly={!list.editable}
                    aria-invalid={link.prefix_error ? "true" : undefined}
                    oninput={(e) => row("WebLinkTyped", server.url, scope, link, { prefix: e.currentTarget.value })}
                    onchange={(e) => row("WebLinkEdited", server.url, scope, link, { prefix: e.currentTarget.value })}
                    onkeydown={(e) => entered(e) && row("WebLinkEdited", server.url, scope, link, { prefix: e.currentTarget.value })}
                  />
                </label>
                <label>
                  <span class="sr-only">{t("ui-settings-web-links-url")}</span>
                  <input
                    value={link.url}
                    readonly={!list.editable}
                    aria-invalid={link.url_error ? "true" : undefined}
                    use:focusWhen={scope === "Own" && server.focused_own_row === link.id}
                    oninput={(e) => row("WebLinkTyped", server.url, scope, link, { url: e.currentTarget.value })}
                    onchange={(e) => row("WebLinkEdited", server.url, scope, link, { url: e.currentTarget.value })}
                    onkeydown={(e) => entered(e) && row("WebLinkEdited", server.url, scope, link, { url: e.currentTarget.value })}
                  />
                </label>
                {#if list.editable}
                  <button type="button" aria-label={t("ui-settings-remove")} onclick={() => send({ WebLinkRemoved: { server: server.url, scope, id: link.id } })}>×</button>
                  <SaveMark parts={["web-link", server.url, scopeId(scope), link.id]} />
                {/if}
                {#if link.prefix_error}<small class="query-error">{m(link.prefix_error)}</small>{/if}
                {#if link.url_error}<small class="query-error">{m(link.url_error)}</small>{/if}
                {#if list.removal?.id === link.id}
                  <InlineConfirm
                    label={m(list.removal.question)}
                    confirmLabel={m(list.removal.confirm)}
                    onconfirm={() => send({ WebLinkRemoveConfirmed: { server: server.url, scope } })}
                    oncancel={() => send({ WebLinkRemoveCancelled: { server: server.url, scope } })}
                  >
                    <span>{m(list.removal.question)}</span>
                  </InlineConfirm>
                {/if}
              </li>
            {:else}
              <li class="muted">{t("ui-settings-web-links-none")}</li>
            {/each}
          </ul>
          {#if list.editable}
            <form class="web-links-add" onsubmit={(e) => add(e, server.url, scope, list)}>
              <label>
                <span class="sr-only">{t("ui-settings-web-links-new-prefix")}</span>
                <input placeholder="/media" value={list.new.prefix} oninput={(e) => typeNew(server.url, scope, list, { prefix: e.currentTarget.value })} />
              </label>
              <label>
                <span class="sr-only">{t("ui-settings-web-links-new-url")}</span>
                <input placeholder="https://files.example/media" value={list.new.url} oninput={(e) => typeNew(server.url, scope, list, { url: e.currentTarget.value })} />
              </label>
              <button type="submit" class="accent">{t("ui-settings-web-links-add")}</button>
            </form>
            <!-- one line, there from the start: a store that begins as a field is left moves nothing (the focus rule) -->
            {@const saving = listSaving(server.url, scope, list)}
            <p class="web-links-status" class:muted={saving} class:query-error={!saving && !!list.error} aria-live="polite">{#if saving}<span aria-hidden="true">{t("ui-settings-saving")}</span>{:else if list.error}{m(list.error)}{/if}</p>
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
