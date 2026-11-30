<script lang="ts">
  import { m, t } from "../lib/i18n.svelte";
  import type { ModelEvent, ViewState } from "../lib/types";

  let { view, send }: { view: ViewState; send: (e: ModelEvent) => void } = $props();
  let input: HTMLInputElement | undefined = $state();
  let saveOpen = $state(false);

  // The model owns the text and the cursor: chip edits and suggestions
  // rewrite them, so the field follows the view.
  $effect(() => {
    if (!input) return;
    if (input.value !== view.query) input.value = view.query;
    if (document.activeElement === input && input.selectionStart !== view.cursor) {
      input.setSelectionRange(view.cursor, view.cursor);
    }
  });
  export function focus() {
    input?.focus();
  }
  /** Whether `element` is the Query field itself. */
  export function owns(element: Element | null): boolean {
    return element !== null && element === input;
  }

  function cursor() {
    if (input) send({ CursorMoved: input.selectionStart ?? 0 });
  }
</script>

<div class="query-bar">
  <div class="query-field">
    <input
      bind:this={input}
      type="search"
      class="query"
      data-query-field
      role="combobox"
      aria-expanded={view.suggestions.length > 0 || view.history !== null}
      aria-controls="suggestions"
      aria-label={t("ui-search-placeholder")}
      placeholder={t("ui-search-placeholder")}
      autocomplete="off"
      spellcheck="false"
      oninput={(e) => send({ QueryChanged: e.currentTarget.value })}
      onkeyup={cursor}
      onclick={cursor}
      onfocus={() => send({ FocusChanged: "Query" })}
      onblur={() => send("QueryBlurred")}
    />
    {#if view.can_save}
      <span class="save-wrap">
        <button type="button" class="star" title={t("ui-save-search")} aria-label={t("ui-save-search")} aria-expanded={saveOpen} onclick={() => (saveOpen = !saveOpen)}>☆</button>
        {#if saveOpen}
          <ul role="menu" class="menu popover">
            {#each view.save_targets as store (JSON.stringify(store))}
              <li role="none">
                <button
                  type="button"
                  role="menuitem"
                  onclick={() => {
                    saveOpen = false;
                    send({ SaveSearchRequested: { name: null, store } });
                  }}>{t(`ui-save-where-${store === "Local" ? "Local" : "Account"}`)}</button
                >
              </li>
            {/each}
          </ul>
        {/if}
      </span>
    {/if}
    {#if view.suggestions.length > 0}
      <ul id="suggestions" role="listbox" class="suggestions popover">
        {#each view.suggestions as s (s)}
          <li role="option" aria-selected="false">
            <button type="button" onmousedown={(e) => e.preventDefault()} onclick={() => send({ SuggestionAccepted: s })}>{s}</button>
          </li>
        {/each}
      </ul>
    {:else if view.history !== null}
      <ul id="suggestions" role="listbox" class="suggestions popover history">
        {#each view.history as h, i (h)}
          <li role="option" aria-selected={i === view.history_highlight} class:highlighted={i === view.history_highlight}>
            <button type="button" onmousedown={(e) => e.preventDefault()} onclick={() => send({ HistoryItemChosen: h })}>{h}</button>
          </li>
        {/each}
        <li class="history-close"><button type="button" onmousedown={(e) => e.preventDefault()} onclick={() => send("HistoryDismissed")}>{t("ui-clear")}</button></li>
      </ul>
    {/if}
  </div>
  {#if view.history_requestable && view.history === null}
    <button type="button" class="history-button" title={t("ui-recent")} aria-label={t("ui-recent")} onclick={() => send("HistoryRequested")}>⌄</button>
  {/if}
</div>
{#if view.query_error}
  <p class="query-error" role="alert">{m(view.query_error)}</p>
{/if}
{#if view.saved_search_notice}
  <p class="notice" role="status">{m(view.saved_search_notice)}</p>
{/if}
