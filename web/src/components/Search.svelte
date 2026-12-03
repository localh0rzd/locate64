<script lang="ts">
  import { untrack } from "svelte";
  import type { Host } from "../lib/host";
  import type { ViewState } from "../lib/types";
  import ActionBar from "./ActionBar.svelte";
  import Chips from "./Chips.svelte";
  import Header from "./Header.svelte";
  import Preview from "./Preview.svelte";
  import QueryBar from "./QueryBar.svelte";
  import Results from "./Results.svelte";
  import Sheet from "./Sheet.svelte";
  import Sidebar from "./Sidebar.svelte";
  import StartPanel from "./StartPanel.svelte";
  import StatusBar from "./StatusBar.svelte";
  import Toolbar from "./Toolbar.svelte";
  import { m, t } from "../lib/i18n.svelte";

  let {
    view,
    host,
    base,
    notice,
    ondismiss,
  }: {
    view: ViewState;
    host: Pick<Host, "send" | "pressKey" | "loadPreview" | "resolve">;
    base: string;
    notice: string | null;
    ondismiss: () => void;
  } = $props();

  const send = (e: Parameters<Host["send"]>[0]) => host.send(e);
  let queryBar: ReturnType<typeof QueryBar> | undefined = $state();
  let results: ReturnType<typeof Results> | undefined = $state();
  let sidebar: ReturnType<typeof Sidebar> | undefined = $state();
  let sheet: ReturnType<typeof Sheet> | undefined = $state();

  const TEXT_INPUTS = new Set(["text", "search", "password", "email", "url", "tel", "number", "range", ""]);

  /** A field the User types into, other than the Query: the keys are its own, not the model's. */
  function isOtherEditor(el: Element | null): boolean {
    if (!el || el.hasAttribute("data-query-field")) return false;
    if (el instanceof HTMLInputElement) return TEXT_INPUTS.has(el.type);
    return el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement || (el as HTMLElement).isContentEditable;
  }

  // The model says where focus is. The page follows when the model's focus
  // changed, and after something the User just did (a click on a toolbar
  // button leaves the page's focus there): then, if the page's focus is not in
  // that region, it goes back. A view that comes from a timer, a search page,
  // a stream batch or the Server's events moves nothing, so the Tab focus is
  // not pulled away when results arrive; a field the User types into is left alone.
  let appliedFocus: string | null = null;
  let userAction = false;
  // The view that follows a blur of the Query field: the User has already moved the
  // focus (Tab, a tap); the page does not move it again, it only takes note of the model's.
  let blurView = false;
  function sendFromQuery(e: Parameters<Host["send"]>[0]) {
    if (e === "QueryBlurred") blurView = true;
    // the browser blurs a focused field as it removes the window, when the App has already dropped the Host
    (host as typeof host | null)?.send(e);
  }
  function noteUserAction() {
    userAction = true;
    // the view the action causes is built in the same task; later ones are not the User's
    setTimeout(() => (userAction = false), 0);
  }

  $effect(() => {
    const target = view.focus;
    untrack(() => {
      const changed = target !== appliedFocus;
      appliedFocus = target;
      if (blurView) {
        blurView = false;
        userAction = false;
        return;
      }
      if (!changed && !userAction) return;
      userAction = false;
      const active = document.activeElement;
      if (isOtherEditor(active)) return;
      const inside =
        target === "Query"
          ? !!queryBar?.owns(active)
          : target === "Results"
            ? !!results?.owns(active)
            : !!(sheet?.owns(active) || sidebar?.owns(active));
      if (inside) return;
      if (target === "Query") queryBar?.focus();
      else if (target === "Results") results?.focus();
      else if (sheet) sheet.focus();
      else sidebar?.focus();
    });
  });

  // Every key goes to the model, from wherever the page's focus is, except
  // the keys of a text field of its own and Enter/Space on a button, link,
  // checkbox or radio (that is the control's own activation). The browser's
  // own handling stops only for keys the model claims. A character the model
  // leaves alone while the Query has focus goes to the field, wherever the
  // page's focus was.
  const ACTIVATES = "button, a, summary, [role=menuitem], input[type=checkbox], input[type=radio]";
  function onwindowkeydown(e: KeyboardEvent) {
    if (e.isComposing || e.keyCode === 229) return;
    const target = e.target as Element | null;
    if (isOtherEditor(target)) return;
    const activation = e.key === "Enter" || e.key === " ";
    if (activation && target?.closest(ACTIVATES)) return;
    const claimed = host.pressKey(e);
    if (claimed) {
      e.preventDefault();
    } else if (
      view.focus === "Query" &&
      !queryBar?.owns(target) &&
      e.key !== " " &&
      [...e.key].length === 1 &&
      !e.ctrlKey &&
      !e.metaKey &&
      !e.altKey
    ) {
      queryBar?.focus();
    }
  }
</script>

<svelte:window onkeydown={onwindowkeydown} onkeydowncapture={noteUserAction} onclickcapture={noteUserAction} />

{#snippet preview()}
  <Preview {view} {send} load={(row, signal) => host.loadPreview(row, signal)} resolve={(url) => host.resolve(url)} />
{/snippet}

<div class="window-layout" class:phone={view.phone}>
  <!-- inert while a sheet is open: the sheet is the only thing the User can reach -->
  <div class="underlay" inert={view.sheet !== null}>
  {#if view.header}<Header header={view.header} {send} />{/if}
  {#if notice}<p class="notice banner" role="alert">{notice} <button type="button" class="small" aria-label={t("ui-dismiss")} onclick={ondismiss}>×</button></p>{/if}
  <div class="top">
    <QueryBar bind:this={queryBar} {view} send={sendFromQuery} />
    <Chips chips={view.chips} filterMenu={view.filter_menu} notice={view.chip_notice} phone={view.phone} {send} />
    <Toolbar {view} {send} />
  </div>
  <div class="body">
    {#if !view.phone && !view.sidebar.collapsed}<Sidebar bind:this={sidebar} {view} {send} />{/if}
    <main class="main">
      {#if view.mode === "StartPanel" && view.start_panel}
        <StartPanel panel={view.start_panel} notice={view.notice} {send} />
      {:else}
        {#if view.rows.length === 0 && view.notice}<p class="notice empty" role="status">{m(view.notice)}</p>{/if}
        <Results bind:this={results} {view} {send} {base} />
      {/if}
    </main>
    {#if !view.phone && view.preview_open}{@render preview()}{/if}
  </div>
  <ActionBar {view} {send} />
  <StatusBar {view} {send} />
  </div>
  {#if view.phone && view.sheet === "Sources"}
    <Sheet bind:this={sheet} label={t("ui-sources")} onclose={() => send({ SheetClosed: "Sources" })}>
      <Sidebar bind:this={sidebar} {view} {send} />
    </Sheet>
  {:else if view.phone && view.sheet === "Preview"}
    <Sheet bind:this={sheet} label={t("ui-preview")} onclose={() => send({ SheetClosed: "Preview" })}>
      {@render preview()}
    </Sheet>
  {/if}
</div>
