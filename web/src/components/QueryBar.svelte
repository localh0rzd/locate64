<script lang="ts">
  import { clamp } from "../lib/clamp";
  import { menuKeys } from "../lib/menu-keys";
  import { m, t } from "../lib/i18n.svelte";
  import type { ModelEvent, ViewState } from "../lib/types";

  let { view, send }: { view: ViewState; send: (e: ModelEvent) => void } = $props();
  let input: HTMLInputElement | undefined = $state();
  let saveOpen = $state(false);

  // The model owns the text and the cursor: chip edits and suggestions
  // rewrite them, so the field follows the view, but only when the model
  // itself changed them. A view that comes for anything else (a stream batch,
  // the end of a search) must not undo what the User did to the field since:
  // a selection (Ctrl+A) before its key comes up, say.
  let shown: { query: string; cursor: number } | null = null;
  $effect(() => {
    if (!input) return;
    const { query, cursor } = view;
    if (shown?.query === query && shown.cursor === cursor) return;
    if (input.value !== query) input.value = query;
    // the caret is placed in the focused field only: an unfocused one takes it from a later view
    if (document.activeElement !== input) {
      // what the field holds is no longer what the focused field last showed: the same view later must write it again
      shown = null;
      return;
    }
    shown = { query, cursor };
    // the model counts characters, the field UTF-16 units
    const at = unitsAt(query, cursor);
    if (input.selectionStart !== at || input.selectionEnd !== at) input.setSelectionRange(at, at);
  });
  /** The field itself produced `query` and `cursor`, which the model is told: nothing to write back. */
  function adopt(query: string, cursor: number) {
    shown = { query, cursor };
  }
  export function focus() {
    input?.focus();
  }
  /** Whether `element` is the Query field itself. */
  export function owns(element: Element | null): boolean {
    return element !== null && element === input;
  }

  /** The model counts characters, the field UTF-16 units: the field's caret, in characters. */
  function caretChars(field: HTMLInputElement): number {
    return [...field.value.slice(0, field.selectionStart ?? 0)].length;
  }
  /** A cursor in characters, as an offset in UTF-16 units of `text`. */
  function unitsAt(text: string, chars: number): number {
    return [...text].slice(0, chars).join("").length;
  }

  function cursor() {
    if (!input) return;
    // a selection (Tab into the field selects all) is not the User placing the caret: Autocomplete,
    // closed by the blur, stays closed
    const selecting = input.selectionStart !== input.selectionEnd;
    const at = caretChars(input);
    adopt(input.value, at);
    send(selecting ? { CursorSynced: at } : { CursorMoved: at });
  }

  /** The × empties the Query, as Escape does through the model's `Cancel`; the focus stays in the field. */
  function clear() {
    send({ QueryChanged: "" });
    send({ CursorMoved: 0 });
    input?.focus();
  }

  // The caret goes with the edit: an edit alone leaves the model's cursor where
  // it was, and the field would follow it there before the key comes up.
  function edited() {
    if (!input) return;
    const at = caretChars(input); // before the model hears of the edit: its reply moves the caret
    adopt(input.value, at);
    send({ QueryChanged: input.value });
    send({ CursorMoved: at });
  }
</script>

<div class="query-bar">
  <div class="query-field">
    <input
      bind:this={input}
      type="search"
      class="query"
      class:has-star={view.can_save}
      data-query-field
      role="combobox"
      aria-expanded={view.suggestions.length > 0 || view.history !== null}
      aria-controls="suggestions"
      aria-label={t("ui-search-placeholder")}
      placeholder={t("ui-search-placeholder")}
      autocomplete="off"
      spellcheck="false"
      oninput={edited}
      onkeyup={cursor}
      onclick={cursor}
      onfocus={() => send({ FocusChanged: "Query" })}
      onblur={() => send("QueryBlurred")}
    />
    <!-- the slot stays when the Query is empty: the field never changes width under the pointer -->
    <button
      type="button"
      class="clear-query"
      class:vacant={view.query === ""}
      aria-label={t("ui-clear-query")}
      title={t("ui-clear-query")}
      tabindex={view.query === "" ? -1 : 0}
      aria-hidden={view.query === "" ? "true" : undefined}
      onmousedown={(e) => e.preventDefault()}
      onclick={clear}>×</button
    >
    {#if view.can_save}
      <span class="save-wrap">
        <button type="button" class="star" title={t("ui-save-search")} aria-label={t("ui-save-search")} aria-haspopup="menu" aria-expanded={saveOpen} onclick={() => (saveOpen = !saveOpen)}>☆</button>
        {#if saveOpen}
          <ul role="menu" class="menu popover" use:clamp use:menuKeys={() => (saveOpen = false)}>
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
      <ul id="suggestions" role="listbox" class="suggestions popover" use:clamp>
        {#each view.suggestions as s (s)}
          <li role="option" aria-selected="false">
            <button type="button" onmousedown={(e) => e.preventDefault()} onclick={() => send({ SuggestionAccepted: s })}>{s}</button>
          </li>
        {/each}
      </ul>
    {:else if view.history !== null}
      <ul id="suggestions" role="listbox" class="suggestions popover history" use:clamp>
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
    <button type="button" class="history-button" title={t("ui-recent")} aria-label={t("ui-recent")} onclick={() => send("HistoryRequested")}
      ><svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" /></svg></button
    >
  {/if}
</div>
{#if view.query_error || view.saved_search_notice}
  <div class="toolbar-overlays">
    {#if view.query_error}<p class="query-error" role="alert">{m(view.query_error)}</p>{/if}
    {#if view.saved_search_notice}<p class="notice" role="status">{m(view.saved_search_notice)}</p>{/if}
  </div>
{/if}
