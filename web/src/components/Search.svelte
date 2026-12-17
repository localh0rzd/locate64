<script lang="ts">
  import { untrack } from "svelte";
  import type { Host } from "../lib/host";
  import type { LocalState } from "../lib/storage";
  import type { ViewState } from "../lib/types";
  import ActionBar from "./ActionBar.svelte";
  import Chips from "./Chips.svelte";
  import MenuBar from "./MenuBar.svelte";
  import Header from "./Header.svelte";
  import MediaViewer from "./MediaViewer.svelte";
  import Preview from "./Preview.svelte";
  import QueryBar from "./QueryBar.svelte";
  import Results from "./Results.svelte";
  import Sheet from "./Sheet.svelte";
  import Sidebar from "./Sidebar.svelte";
  import StartPanel from "./StartPanel.svelte";
  import StatusBar from "./StatusBar.svelte";
  import Toolbar from "./Toolbar.svelte";
  import { t } from "../lib/i18n.svelte";
  import { hitKey, sameHit } from "../lib/ids";
  import type { Row } from "../lib/types";
  import { focusedRow, neighbour, viewerKind } from "../lib/viewer";

  let {
    view,
    host,
    base,
    notice,
    ondismiss,
    modal = false,
    admin = false,
    local,
    onanother = null,
    noticeAction = null,
  }: {
    view: ViewState;
    host: Pick<Host, "send" | "pressKey" | "loadPreview" | "resolve"> & Partial<Pick<Host, "thumbnails">>;
    base: string;
    notice: string | null;
    ondismiss: () => void;
    /** A dialog (Settings) is open over the window: it gets the keys and the focus, the window is inert. */
    modal?: boolean;
    /** The viewer is the Admin of this Server (Tools has "Add a folder…"). */
    admin?: boolean;
    /** The browser's storage, where the dragged column widths are kept. */
    local?: Pick<LocalState, "columnWidths" | "saveColumnWidths">;
    /** Signed in by Cloudflare Access: the User menu offers "Sign in as another user". */
    onanother?: (() => void) | null;
    /** An action the notice offers beside its dismiss button. */
    noticeAction?: { label: string; run: () => void } | null;
  } = $props();

  // Busy feedback: a search that lasts BUSY_DELAY_MS dims the Hits and shows a spinner; a fast one shows nothing.
  const BUSY_DELAY_MS = 150;
  let busy = $state(false);
  // Only the flag: every new view object must not restart the timer.
  const searching = $derived(view.searching);
  $effect(() => {
    if (!searching) {
      busy = false;
      return;
    }
    const timer = setTimeout(() => (busy = true), BUSY_DELAY_MS);
    return () => clearTimeout(timer);
  });

  const send = (e: Parameters<Host["send"]>[0]) => host.send(e);

  // The Viewer: the focused picture or video, large, in a dialog over the window (Enter on the Hit, or a click on
  // its picture once it has the focus). On the web Enter on a Hit opens nothing else (the model has no Open there), so the page takes it.
  // While it is open it is the window's dialog: it has the keys and the focus, the window is inert.
  const viewer = $derived(view.viewer_open);
  const blocked = $derived(modal || viewer);
  // While the results come in the focused Hit may move out of the rows the view holds for a moment: the Viewer
  // keeps showing it rather than go blank.
  let lastViewed: Row | null = null;
  const viewed: Row | null = $derived.by(() => {
    if (!viewer) return (lastViewed = null);
    const row = focusedRow(view);
    if (row) return (lastViewed = row);
    return lastViewed && sameHit(lastViewed, view.focused_hit) ? lastViewed : null;
  });
  const previous = $derived(viewer ? neighbour(view, -1) : null);
  const next = $derived(viewer ? neighbour(view, 1) : null);
  // the direction the Viewer goes past Hits it cannot show, while the focus moves one by one beyond the rows the view holds
  let seeking: 1 | -1 | 0 = 0;
  function openViewer(row: Row) {
    if (viewerKind(row)) send("ViewerOpened");
  }
  function closeViewer() {
    send("ViewerClosed");
  }
  // However the Viewer closes (Escape, or the model: the Hit went away), the Hit seen last keeps the focus, in the list it came from.
  let wasViewer = false;
  $effect(() => {
    const open = viewer;
    untrack(() => {
      if (wasViewer && !open) {
        seeking = 0;
        setTimeout(() => results?.focus(), 0);
      }
      wasViewer = open;
    });
  });
  function step(direction: 1 | -1) {
    const target = neighbour(view, direction);
    if (target === null) {
      seeking = 0;
      return;
    }
    if (target === "beyond") {
      // the model moves the focus one Hit on and scrolls the list there; the effect below goes on from it
      seeking = direction;
      send({ FocusChanged: "Results" });
      host.pressKey({ key: direction > 0 ? "ArrowDown" : "ArrowUp", ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }, false);
      return;
    }
    seeking = 0;
    send({ HitClicked: { hit: hitKey(target), modifier: "Plain" } });
  }
  $effect(() => {
    if (!viewer) return;
    const row = focusedRow(view);
    // the model closes the Viewer when the Hits went away (another Query, the Source unchecked)
    if (seeking === 0 || !row) return;
    if (viewerKind(row)) {
      seeking = 0;
      return;
    }
    untrack(() => step(seeking as 1 | -1));
  });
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
  let wasModal = false;
  function sendFromQuery(e: Parameters<Host["send"]>[0]) {
    if (e === "QueryBlurred") blurView = true;
    // the browser blurs a focused field as it removes the window, when the App has already dropped the Host
    (host as typeof host | null)?.send(e);
  }
  function noteUserAction() {
    // what is done in a dialog over the window is not the window's: the focus is not moved after it
    if (blocked) return;
    userAction = true;
    // the view the action causes is built in the same task; later ones are not the User's
    setTimeout(() => (userAction = false), 0);
  }

  $effect(() => {
    const target = view.focus;
    if (blocked) {
      wasModal = true;
      return;
    }
    untrack(() => {
      if (wasModal) {
        // the dialog just closed: it gave the focus back itself; only take note of the model's
        wasModal = false;
        appliedFocus = target;
        userAction = false;
        return;
      }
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
  // own handling stops only for keys the model claims.
  const ACTIVATES = "button, a, summary, [role=menuitem], input[type=checkbox], input[type=radio]";
  function onwindowkeydown(e: KeyboardEvent) {
    if (blocked || e.isComposing || e.keyCode === 229) return;
    const target = e.target as Element | null;
    if (isOtherEditor(target)) return;
    const activation = e.key === "Enter" || e.key === " ";
    if (activation && target?.closest(ACTIVATES)) return;
    if (e.key === "Enter" && !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && (view.focus === "Results" || !!results?.owns(target)) && !queryBar?.owns(target)) {
      const row = focusedRow(view);
      if (row && viewerKind(row)) {
        e.preventDefault();
        return openViewer(row);
      }
    }
    // A key the Query field did not get (the page focus was elsewhere) is typed
    // into the Query by the model.
    if (host.pressKey(e, !!queryBar?.owns(target))) e.preventDefault();
  }
</script>

<svelte:window onkeydown={onwindowkeydown} onkeydowncapture={noteUserAction} onclickcapture={noteUserAction} />

{#snippet preview()}
  <Preview {view} {send} load={(row, signal) => host.loadPreview(row, signal)} resolve={(url) => host.resolve(url)} />
{/snippet}

<div class="window-layout" class:phone={view.phone}>
  <!-- inert while a sheet is open: the sheet is the only thing the User can reach -->
  <div class="underlay" inert={view.sheet !== null || blocked}>
  <MenuBar {send} guest={view.header?.guest === true} {admin} viewModes={view.view_modes} viewMode={view.view_mode} phoneThumbnailSize={view.phone ? view.thumbnail_size : null} />
  {#if view.header}<Header header={view.header} {send} {onanother} />{/if}
  {#if notice}<p class="notice banner" role="alert">{notice} {#if noticeAction}<button type="button" class="small" onclick={noticeAction.run}>{noticeAction.label}</button>{/if} <button type="button" class="small" aria-label={t("ui-dismiss")} onclick={ondismiss}>×</button></p>{/if}
  {#if view.hit_link_gone}<p class="notice banner" role="alert">{t("ui-hit-link-gone")} <button type="button" class="small" onclick={() => send("HitLinkGoneDismissed")}>{t("ui-hit-link-back")}</button></p>{/if}
  <Toolbar {view} {send}>
    {#snippet query()}<QueryBar bind:this={queryBar} {view} send={sendFromQuery} />{/snippet}
  </Toolbar>
  <Chips chips={view.chips} filterMenu={view.filter_menu} notice={view.chip_notice} {send} />
  <div class="body">
    {#if !view.phone && !view.sidebar.collapsed}<Sidebar bind:this={sidebar} {view} {send} />{/if}
    <main class="main" class:busy>
      {#if view.header?.guest}
        <p class="guest-note">{t("ui-guest-note")} <button type="button" class="link" onclick={() => send({ UserMenuItemChosen: { item: "SignIn", server: null } })}>{t("ui-SignIn")}</button></p>
      {/if}
      {#if view.mode === "StartPanel" && view.start_panel}
        <StartPanel panel={view.start_panel} notice={view.notice} {send} />
      {:else}
        <Results bind:this={results} {view} {send} {base} {local} thumbnails={host.thumbnails} onview={openViewer} />
      {/if}
    </main>
    {#if !view.phone && view.preview_open}{@render preview()}{/if}
  </div>
  <ActionBar {view} {send} />
  <StatusBar {view} {send} {busy} />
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
  {#if viewer}
    <MediaViewer
      row={viewed}
      position={view.focused_row === null ? null : view.focused_row + 1}
      total={view.row_count}
      canPrevious={previous !== null}
      canNext={next !== null}
      onstep={step}
      onclose={closeViewer}
      load={(row, signal) => host.loadPreview(row, signal)}
      resolve={(url) => host.resolve(url)}
    />
  {/if}
</div>
