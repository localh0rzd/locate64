<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { clamp } from "../lib/clamp";
  import { menuKeys } from "../lib/menu-keys";
  import { draggedWidth, fittedWidths, hasDragged, trackCss } from "../lib/column-widths";
  import type { DraggedWidths, Layout, WidthKey } from "../lib/column-widths";
  import { formatDate, formatDay, highlight } from "../lib/format";
  import { hitKey, sameHit } from "../lib/ids";
  import { m, page, t } from "../lib/i18n.svelte";
  import { apiUrl, databasePath } from "../lib/base";
  import type { LocalState } from "../lib/storage";
  import type { ThumbLoader, ThumbTicket } from "../lib/thumb-loader";
  import { CELL_EXTRA, filledSize, phoneColumns, resultsBox, tilesPerRow } from "../lib/tile-fit.svelte";
  import type { Column, ModelEvent, Row, ViewState } from "../lib/types";
  import { viewerKind } from "../lib/viewer";

  let {
    view,
    send,
    base,
    local,
    thumbnails,
    onview,
  }: {
    view: ViewState;
    send: (e: ModelEvent) => void;
    base: string;
    /** Where the dragged column widths are kept (the browser's storage); without it they last as long as this component. */
    local?: Pick<LocalState, "columnWidths" | "saveColumnWidths">;
    /** Fetches the tiles' pictures, those in view first; unset: tiles show only their placeholder. */
    thumbnails?: Pick<ThumbLoader, "request">;
    /** A click on the focused Hit's picture (its icon in a list): the page opens it in the Viewer. */
    onview?: (row: Row) => void;
  } = $props();

  // A finger needs taller rows than a mouse pointer (a tablet, a touch laptop).
  const coarse = typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches;
  const ROW_H = coarse ? 40 : 30;
  const PHONE_ROW_H = 60;
  const OVERSCAN = 6;
  const OPTIONAL: Column[] = ["created", "ext", "type", "flags"];
  // List: the name, then its folder (without the columns, a grid would stack them).
  const LIST_COLUMNS = "minmax(96px, 2fr) minmax(72px, 3fr)";

  let scroller: HTMLDivElement | undefined = $state();
  let viewportH = $state(600);
  let viewportW = $state(800);
  // The vertical scrollbar's share of the scroller (reserved always in Details, `scrollbar-gutter`): the header has no scrollbar, so its padding grows by this.
  let scrollerW = $state(0);
  const gutter = $derived(Math.max(0, scrollerW - viewportW));
  let scrollTop = $state(0);
  let columnMenu = $state(false);
  // The header's own buttons sit at its right end: the columns (header and rows alike) stop before them.
  // The buttons never change the width of that slot (Ranked is hidden, not removed), so nothing shifts when a sort is picked.
  let headerToolsWidth = $state(160);
  const columnsPadding = $derived(`${headerToolsWidth + 16}px`);
  let menuAt = $state({ x: 0, y: 0 });

  const thumbs = $derived(view.view_mode === "thumbnails");
  // A tile: the square picture plus room for two lines of name below it (12px font on 16px lines), inside 6px padding.
  // The kept size says how many tiles a row holds; they then grow to fill it, no room left unused at the right.
  const keptSize = $derived(view.thumbnail_size ?? 128);
  // (and never a row taller than the results, on a phone on its side)
  const perRow = $derived(!thumbs ? 1 : view.phone ? phoneColumns(viewportW, viewportH || Infinity, keptSize) : tilesPerRow(viewportW, keptSize));
  // the View menu's slider steps by the same box
  $effect(() => {
    resultsBox.width = viewportW;
    resultsBox.height = viewportH;
  });
  const thumbSize = $derived(thumbs ? filledSize(viewportW, perRow) : keptSize);
  const cellW = $derived(thumbSize + CELL_EXTRA);
  const cellH = $derived(thumbSize + 6 + 4 + 32 + 6);
  const twoLine = $derived(view.phone && view.view_mode === "list");
  const rowH = $derived(twoLine ? PHONE_ROW_H : ROW_H);
  const lineH = $derived(thumbs ? cellH : rowH);
  const lines = $derived(Math.ceil(view.row_count / perRow));
  const firstLine = $derived(Math.max(0, Math.floor(scrollTop / lineH) - OVERSCAN));
  const lastLine = $derived(Math.min(lines, Math.ceil((scrollTop + viewportH) / lineH) + OVERSCAN));
  // The model sends only the rows around the scroll position it was last told (`rows_start` on):
  // until it hears of a jump past them, nothing is drawn rather than rows in the wrong place.
  const visible = $derived.by(() => {
    const from = firstLine * perRow - view.rows_start;
    return from < 0 ? [] : view.rows.slice(from, lastLine * perRow - view.rows_start);
  });
  const topRow = $derived(Math.floor(scrollTop / lineH) * perRow);
  // The widths the user dragged columns to (the host's own presentation: the model does not know them).
  let dragged: DraggedWidths = $state(untrack(() => local?.columnWidths() ?? {}));
  const widthKeys = $derived<WidthKey[]>([...view.columns, ...(view.show_source_column ? (["source"] as const) : [])]);
  // The row's padding (12px left, the header-tools slot right) and the 12px gaps are not the columns'.
  const layout = $derived<Layout>({
    available: viewportW - 12 - (headerToolsWidth + 16) - 12 * (widthKeys.length - 1),
    keys: widthKeys,
    dragged,
    wide: viewportW >= 900,
  });
  // Every column may shrink (the header does not scroll sideways with the rows) and all of them give way together,
  // each down to a floor: in a wide list the dates take their full width first and the name and path share the rest,
  // in a narrow one the name comes first and the dates give way with the others.
  const automaticColumns = $derived(trackCss(widthKeys, viewportW >= 900));
  // Nothing dragged: the automatic tracks as they are. Otherwise every column has a width in pixels, the same for the header and the rows.
  const gridColumns = $derived(hasDragged(layout) ? fittedWidths(layout).map((w) => `${w}px`).join(" ") : automaticColumns);

  // A drag of a grip: the width of its column when the pointer went down, so nothing jumps when it begins.
  let drag: { key: WidthKey; pointerId: number; from: number; width: number; moved: boolean; grip: HTMLElement } | null = null;
  function gripDown(e: PointerEvent, key: WidthKey) {
    if (e.button !== 0 || drag) return;
    const grip = e.currentTarget as HTMLElement;
    drag = { key, pointerId: e.pointerId, from: e.clientX, width: grip.parentElement!.getBoundingClientRect().width, moved: false, grip };
    // the drag works without capture too; capture throws NotFoundError for a pointer that is no longer active
    try {
      grip.setPointerCapture?.(e.pointerId);
    } catch {}
  }
  function gripMove(e: PointerEvent) {
    if (!drag || e.pointerId !== drag.pointerId) return;
    // the button went up where nobody heard of it (another window, a lost capture)
    if (e.buttons === 0) return endDrag();
    const width = draggedWidth({ ...layout, key: drag.key, wanted: drag.width + e.clientX - drag.from });
    if (width === (dragged[drag.key] ?? drag.width)) return;
    drag.moved = true;
    dragged = { ...dragged, [drag.key]: width };
  }
  /** The end of a drag (the button went up, the browser took the pointer away, or the grip went): the width is kept and remembered. */
  function endDrag() {
    if (!drag) return;
    const { moved, grip, pointerId } = drag;
    drag = null;
    if (moved) local?.saveColumnWidths(dragged);
    // throws NotFoundError when the pointer is no longer active (a touch that ended, a page going away)
    try {
      if (grip.isConnected) grip.releasePointerCapture?.(pointerId);
    } catch {}
  }
  function gripEnd(e: PointerEvent) {
    if (drag && e.pointerId === drag.pointerId) endDrag();
  }
  function gripReset(key: WidthKey) {
    const { [key]: _gone, ...rest } = dragged;
    dragged = rest;
    local?.saveColumnWidths(dragged);
  }
  // A grip that goes away (another view mode, a column removed) takes its drag with it.
  $effect(() => {
    const here = view.view_mode === "details" && untrack(() => drag === null || widthKeys.includes(drag.key));
    if (!here) untrack(endDrag);
  });
  onDestroy(endDrag);

  // Reported when it changes; the report itself must not re-run the effect.
  let lastReported = "";
  $effect(() => {
    const top_row = topRow;
    const visible_rows = Math.ceil(viewportH / lineH) * perRow;
    const key = `${top_row}:${visible_rows}`;
    if (key === lastReported) return;
    lastReported = key;
    untrack(() => send({ ScrollPositionChanged: { top_row, visible_rows } }));
  });

  // The tiles a row holds, so that Up and Down in the grid go to the tile above and below.
  let lastColumns = 0;
  $effect(() => {
    const per_row = perRow;
    if (!thumbs || per_row === lastColumns) return;
    lastColumns = per_row;
    untrack(() => send({ GridColumnsChanged: { per_row } }));
  });

  // The model moves the scroll position to keep the anchor row still.
  $effect(() => {
    if (scroller && view.scroll_top !== topRow) scroller.scrollTop = Math.floor(view.scroll_top / perRow) * lineH;
  });

  // The focus moving to another Hit (a key, or a click on a row that is half in view) brings its
  // row (its line of tiles in the grid) into view. Only the focused Hit changing does it: neither a render nor a wheel scroll nor the focus
  // moving between the fields pulls the list back.
  let lastFocused: string | null = null;
  $effect(() => {
    const row = view.focused_row;
    const id = view.focused_hit ? JSON.stringify(view.focused_hit) : null;
    untrack(() => {
      if (id === lastFocused) return;
      lastFocused = id;
      if (row == null || !scroller) return;
      const top = Math.floor(row / perRow) * lineH;
      const bottom = top + lineH;
      if (top < scroller.scrollTop) scroller.scrollTop = top;
      else if (bottom > scroller.scrollTop + viewportH) scroller.scrollTop = Math.max(0, bottom - viewportH);
    });
  });

  // The focused Hit, when it is a picture or a video, opens in the Viewer with a click on its picture (on its
  // icon in a list); a magnifier there says so while the pointer is over the Hit. The first click only focuses it,
  // and while more than one Hit is selected a click there only selects.
  const viewable = (row: Row) => !!onview && view.selection.count <= 1 && sameHit(row, view.focused_hit) && viewerKind(row) !== null;
  function click(e: MouseEvent, row: Row) {
    if (longPressed) {
      // the lift of a long press is not a tap
      longPressed = false;
      return;
    }
    const plain = !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey;
    const opens = plain && viewable(row) && !!(e.target as Element | null)?.closest?.(".view-spot");
    send({ HitClicked: { hit: hitKey(row), modifier: e.shiftKey ? "Range" : e.ctrlKey || e.metaKey ? "Toggle" : "Plain" } });
    if (opens) onview?.(row);
  }
  function openMenu(row: Row, x: number, y: number) {
    menuAt = { x, y };
    send({ ContextMenuRequested: { hit: hitKey(row) } });
  }
  function context(e: MouseEvent, row: Row) {
    e.preventDefault();
    // Android sends contextmenu for a long press too: that one is this one
    pressEnd();
    openMenu(row, e.clientX, e.clientY);
  }

  // iOS Safari sends no contextmenu on a long press: a touch held for
  // LONG_PRESS_MS without moving asks for the same menu.
  const LONG_PRESS_MS = 500;
  const LONG_PRESS_SLOP_PX = 10;
  let pressTimer: number | undefined;
  let pressFrom = { x: 0, y: 0 };
  let longPressed = false;
  function pressEnd() {
    window.clearTimeout(pressTimer);
    pressTimer = undefined;
  }
  /** Svelte action: a touch held on `node` opens the menu, as `contextmenu` does elsewhere. */
  function touchHold(node: HTMLElement, fire: (x: number, y: number) => void) {
    const down = (e: PointerEvent) => {
      longPressed = false;
      if (e.pointerType !== "touch") return;
      pressFrom = { x: e.clientX, y: e.clientY };
      window.clearTimeout(pressTimer);
      pressTimer = window.setTimeout(() => {
        pressTimer = undefined;
        longPressed = true;
        fire(pressFrom.x, pressFrom.y);
      }, LONG_PRESS_MS);
    };
    const move = (e: PointerEvent) => {
      if (pressTimer !== undefined && Math.hypot(e.clientX - pressFrom.x, e.clientY - pressFrom.y) > LONG_PRESS_SLOP_PX) pressEnd();
    };
    node.addEventListener("pointerdown", down);
    node.addEventListener("pointermove", move);
    node.addEventListener("pointerup", pressEnd);
    node.addEventListener("pointercancel", pressEnd);
    return {
      update(next: (x: number, y: number) => void) {
        fire = next;
      },
      destroy() {
        node.removeEventListener("pointerdown", down);
        node.removeEventListener("pointermove", move);
        node.removeEventListener("pointerup", pressEnd);
        node.removeEventListener("pointercancel", pressEnd);
        pressEnd();
      },
    };
  }
  function ariaSort(column: Column): "ascending" | "descending" | undefined {
    if (typeof view.sort === "string" || view.sort.key !== column) return undefined;
    return view.sort.direction === "asc" ? "ascending" : "descending";
  }
  function sortMark(column: Column): string {
    if (typeof view.sort === "string" || view.sort.key !== column) return "";
    return view.sort.direction === "asc" ? " ▲" : " ▼";
  }
  function icon(row: Row): string {
    return row.hit.type === "dir" ? "📁" : row.hit.type === "link" ? "🔗" : "📄";
  }
  // The tile's placeholder: what kind of file it is, until (or instead of) its thumbnail.
  const IMAGE_EXTS = new Set(["jpg", "jpeg", "jpe", "png", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif", "avif", "svg", "ico", "jxl", "raw", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "psd"]);
  const VIDEO_EXTS = new Set(["mp4", "m4v", "mkv", "mov", "avi", "webm", "wmv", "flv", "mpg", "mpeg", "3gp", "ts", "mts", "m2ts", "ogv"]);
  const AUDIO_EXTS = new Set(["mp3", "flac", "ogg", "oga", "opus", "wav", "m4a", "aac", "wma"]);
  function tileIcon(row: Row): string {
    if (row.hit.type !== "file") return icon(row);
    const dot = row.hit.name.lastIndexOf(".");
    const ext = dot > 0 ? row.hit.name.slice(dot + 1).toLowerCase() : "";
    if (IMAGE_EXTS.has(ext)) return "🖼️";
    if (VIDEO_EXTS.has(ext)) return "🎞️";
    if (AUDIO_EXTS.has(ext)) return "🎵";
    if (ext === "pdf") return "📕";
    return "📄";
  }
  // How far a line of tiles is from the view: 0 inside it, else how many lines away (the overscan above and below).
  const viewFirst = $derived(Math.floor(scrollTop / lineH));
  const viewLast = $derived(Math.ceil((scrollTop + viewportH) / lineH) - 1);
  function linesAway(line: number): number {
    return line < viewFirst ? viewFirst - line : line > viewLast ? line - viewLast : 0;
  }
  function noThumbnail(img: HTMLImageElement) {
    img.parentElement?.classList.remove("pending");
    img.hidden = true;
  }
  // The tile's picture through the loader, so tiles in view are fetched first and a tile that leaves stops its request.
  function thumbnail(img: HTMLImageElement, params: { url: string; priority: number }) {
    let url = params.url;
    let ticket: ThumbTicket | null = null;
    const start = () => {
      if (!thumbnails) return noThumbnail(img);
      ticket = thumbnails.request(url, params.priority, (src) => (src ? (img.src = src) : noThumbnail(img)));
    };
    start();
    return {
      update(next: { url: string; priority: number }) {
        if (next.url !== url) {
          ticket?.cancel();
          url = next.url;
          params = next;
          start();
        } else ticket?.setPriority(next.priority);
      },
      destroy() {
        ticket?.cancel();
      },
    };
  }
  function thumbUrl(row: Row): string {
    const p = databasePath(row.source, "thumbnail", row.hit.path, `&size=${view.thumbnail_bucket ?? 128}`);
    return apiUrl(base, p);
  }
  function cell_text(row: Row, column: Column): string {
    switch (column) {
      case "modified":
        return formatDate(page.language, row.hit.mtime);
      case "created":
        return row.hit.btime === null ? "" : formatDate(page.language, row.hit.btime);
      case "ext":
        return row.display.ext;
      case "type":
        return row.display.type;
      case "flags":
        return row.display.flags;
      default:
        return "";
    }
  }

  export function focus() {
    scroller?.focus();
  }
  /** Whether `element` is inside the list. */
  export function owns(element: Element | null): boolean {
    return element !== null && !!scroller?.contains(element);
  }
</script>

{#snippet marked(text: string, ranges: [number, number][])}
  {#each highlight(text, ranges) as run, i (i)}{#if run.match}<mark>{run.text}</mark>{:else}{run.text}{/if}{/each}
{/snippet}

<!-- Beside the sorting button, not in it: grabbing the edge must not sort. Pointer only, as the desktop's. -->
{#snippet grip(key: WidthKey)}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <span
    class="column-grip"
    aria-hidden="true"
    title={t("ui-resize-column", { column: t(`ui-col-${key}`) })}
    onmousedown={(e) => e.preventDefault()}
    onpointerdown={(e) => gripDown(e, key)}
    onpointermove={gripMove}
    onpointerup={gripEnd}
    onpointercancel={gripEnd}
    ondblclick={() => gripReset(key)}
  ></span>
{/snippet}

{#snippet globe()}<span class="globe" role="img" aria-label={t("ui-web-link")}>🌐</span>{/snippet}

{#snippet viewHint()}
  <span class="view-hint" aria-hidden="true">🔍</span>
{/snippet}

{#snippet nameCell(row: Row)}
  {#if viewable(row)}
    <span class="icon view-spot" title={t("ui-viewer-open")}><span aria-hidden="true">{icon(row)}</span>{@render viewHint()}</span>
  {:else}
    <span class="icon" aria-hidden="true">{icon(row)}</span>
  {/if}
  <span class="name">{@render marked(row.hit.name, row.hit.name_match_ranges)}</span>
  {#if row.hit.matched_via_folded_name}
    <span class="folded" title={t("ui-folded-match", { name: row.hit.folded_name ?? "" })}>≈</span>
  {/if}
  {#if row.has_web_link}
    {@render globe()}
  {/if}
{/snippet}

<div class="results" class:thumbnails={thumbs}>
  {#if view.view_mode === "details"}
    <div class="details-header row-grid" role="row" style:grid-template-columns={gridColumns} style:padding-right="{headerToolsWidth + 16 + gutter}px" style:--gutter="{gutter}px">
      {#each view.columns as column (column)}
        <div role="columnheader" class="header-cell" aria-sort={ariaSort(column)}>
          <button type="button" class="column-header" onclick={() => send({ ColumnClicked: column })}>
            {t(`ui-col-${column}`)}{sortMark(column)}
          </button>
          {@render grip(column)}
        </div>
      {/each}
      {#if view.show_source_column}
        <div role="columnheader" class="header-cell">
          <span class="column-header">{t("ui-col-source")}</span>
          {@render grip("source")}
        </div>
      {/if}
      <span class="header-tools" bind:offsetWidth={headerToolsWidth}>
        <!-- one small button, so the columns keep the width: Ranked order and the optional columns are in its menu -->
        <button type="button" class="small" aria-haspopup="menu" aria-expanded={columnMenu} aria-label={t("ui-add-column")} title={t("ui-add-column")} onclick={() => (columnMenu = !columnMenu)}>⋮</button>
        {#if columnMenu}
          <ul class="menu popover" role="menu" use:clamp use:menuKeys={() => (columnMenu = false)}>
            {#if view.sort !== "ranked"}
              <li role="none">
                <button type="button" role="menuitem" onclick={() => { columnMenu = false; send("SortReset"); }}>{t("ui-ranked")}</button>
              </li>
              <li role="separator" class="separator"></li>
            {/if}
            {#each OPTIONAL as column (column)}
              <li role="none">
                <label>
                  <input
                    type="checkbox"
                    checked={view.columns.includes(column)}
                    onchange={(e) => send(e.currentTarget.checked ? { ColumnAdded: column } : { ColumnRemoved: column })}
                  />
                  {t(`ui-col-${column}`)}
                </label>
              </li>
            {/each}
          </ul>
        {/if}
      </span>
    </div>
  {/if}
  <div class="list-area">
  <div
    class="scroller"
    role="listbox"
    aria-multiselectable="true"
    aria-label={t("ui-hits")}
    tabindex="0"
    bind:this={scroller}
    bind:clientHeight={viewportH}
    bind:clientWidth={viewportW}
    bind:offsetWidth={scrollerW}
    class:stable-gutter={view.view_mode === "details"}
    onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}
    onfocus={() => send({ FocusChanged: "Results" })}
  >
    <div class="spacer" style:height="{lines * lineH}px">
      <div class="window" class:grid={thumbs} style:transform="translateY({firstLine * lineH}px)" style:grid-template-columns={thumbs ? `repeat(${perRow}, ${cellW}px)` : undefined}>
        {#each visible as row, i (row.source + "\u0000" + row.hit.path)}
          {#if thumbs}
            <div
              role="option"
              aria-selected={row.selected}
              tabindex="-1"
              class="thumb"
              class:selected={row.selected}
              class:focused={sameHit(row, view.focused_hit)}
              style:width="{cellW}px"
              style:height="{cellH}px"
              title={row.hit.name}
              onclick={(e) => click(e, row)}
              onkeydown={() => {}}
              oncontextmenu={(e) => context(e, row)}
              use:touchHold={(x, y) => openMenu(row, x, y)}
            >
              <span
                class="thumb-image"
                class:pending={row.hit.type === "file"}
                class:view-spot={viewable(row)}
                style:width="{thumbSize}px"
                style:height="{thumbSize}px"
              >
                <span class="icon" aria-hidden="true">{tileIcon(row)}</span>
                {#if row.hit.type === "file"}
                  <!-- Hidden until it has loaded: until then (and when there is none) the placeholder shows. -->
                  <img
                    alt=""
                    use:thumbnail={{ url: thumbUrl(row), priority: linesAway(firstLine + Math.floor(i / perRow)) }}
                    onload={(e) => e.currentTarget.parentElement?.classList.replace("pending", "loaded")}
                    onerror={(e) => noThumbnail(e.currentTarget as HTMLImageElement)}
                  />
                {/if}
                {#if row.has_web_link}<span class="thumb-badge">{@render globe()}</span>{/if}
                {#if viewable(row)}{@render viewHint()}{/if}
              </span>
              <span class="name thumb-name">{@render marked(row.hit.name, row.hit.name_match_ranges)}</span>
            </div>
          {:else}
            <div
              role="option"
              aria-selected={row.selected}
              tabindex="-1"
              class="row row-grid"
              class:two-line={twoLine}
              class:selected={row.selected}
              class:focused={sameHit(row, view.focused_hit)}
              style:height="{rowH}px"
              style:grid-template-columns={view.view_mode === "details" ? gridColumns : twoLine ? undefined : LIST_COLUMNS}
              style:padding-right={view.view_mode === "details" ? columnsPadding : undefined}
              onclick={(e) => click(e, row)}
              onkeydown={() => {}}
              oncontextmenu={(e) => context(e, row)}
              use:touchHold={(x, y) => openMenu(row, x, y)}
            >
              {#if view.view_mode === "details"}
                {#each view.columns as column (column)}
                  {#if column === "name"}
                    <span class="cell name-cell">{@render nameCell(row)}</span>
                  {:else if column === "path"}
                    <span class="cell path-cell" title={row.remapped ? t("ui-published-path", { path: row.hit.path }) : row.path}>{@render marked(row.path, row.path_ranges)}</span>
                  {:else if column === "size"}
                    <!-- the hint follows the Folder size the Hit carries, not its kind -->
                    <span class="cell" title={row.hit.folder_size !== null ? t("ui-indexed-size") : undefined}
                      ><span class="sr-only">{t("ui-col-size")}:{" "}</span>{row.display.size}{#if row.hit.folder_size !== null}<span class="sr-only">{" "}{t("ui-indexed-size")}</span>{/if}</span
                    >
                  {:else}
                    <span class="cell">{cell_text(row, column)}</span>
                  {/if}
                {/each}
                {#if view.show_source_column}<span class="cell">{row.source_name}</span>{/if}
              {:else if twoLine}
                <span class="cell name-cell">{@render nameCell(row)}</span>
                <span class="cell second-line">{[row.path, row.display.size, formatDay(page.language, row.hit.mtime)].filter(Boolean).join(" · ")}</span>
              {:else}
                <span class="cell name-cell">{@render nameCell(row)}</span>
                <span class="cell path-cell">{row.path}</span>
              {/if}
            </div>
          {/if}
        {/each}
      </div>
    </div>
  </div>
  {#if view.row_count === 0 && view.notice}<p class="notice empty" role="status">{m(view.notice)}</p>{/if}
  </div>
  {#if view.new_above > 0}
    <button type="button" class="new-above" onclick={() => send("NewAboveActivated")}>{t("ui-new-above", { count: view.new_above })}</button>
  {/if}
  {#if view.context_menu_open}
    <ul class="menu context-menu" role="menu" style:left="{menuAt.x}px" style:top="{menuAt.y}px" use:clamp use:menuKeys={() => send("ContextMenuDismissed")}>
      {#each view.context_menu as item (item.action)}
        <li role="none">
          <button
            type="button"
            role="menuitem"
            disabled={!item.enabled}
            title={item.disabled_reason ? m(item.disabled_reason) : undefined}
            onclick={() => send({ ActionInvoked: item.action })}>{t(`ui-${item.action}`)}</button
          >
        </li>
      {/each}
      <li role="none"><button type="button" role="menuitem" onclick={() => send("ContextMenuDismissed")}>{t("ui-cancel")}</button></li>
    </ul>
  {/if}
</div>
