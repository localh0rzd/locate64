<script lang="ts">
  import { onMount, tick } from "svelte";
  import { copyText } from "../../lib/clipboard";
  import { createErrorListModel, fetchErrorList, offsetAt, rowWindow, scrollTopAt, scrollTopOf, splitPath, type ErrorRow } from "../../lib/error-list";
  import { page, t } from "../../lib/i18n.svelte";
  import type { ServerApi } from "../../lib/server-api";
  import { showCopyToast } from "../../lib/toast.svelte";
  import type { ErrorListModel } from "../../lib/wasm/locate64_wasm.js";

  /** The Error list of a Database's last Update: grouped by message and folder by the core's model, only the rows on screen drawn. */
  let { database, api, onclose }: { database: string; api: ServerApi; onclose: () => void } = $props();

  const id = $props.id();
  // A finger needs taller rows than a mouse pointer (as the results list).
  const coarse = typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches;
  const ROW_H = coarse ? 40 : 30;
  /** After the last key in the filter, before the list is grouped again. */
  const FILTER_MS = 150;

  // Not reactive: the model is wasm; `changed` says when it answers differently.
  let model: ErrorListModel | null = null;
  let changed = $state(0);
  let status = $state<"loading" | "ready" | "gone" | "failed" | "damaged">("loading");
  let counts = $state({ rows: 0, errors: 0 });
  let filter = $state("");
  let filterTimer: number | undefined;

  let dialog: HTMLElement | undefined = $state();
  let closeButton: HTMLButtonElement | undefined = $state();
  let scroller: HTMLElement | undefined = $state();
  let viewportH = $state(0);
  let scrollTop = $state(0);
  /** The row the keys act on. */
  let active = $state(0);

  // (600 until the scroller has been measured)
  const size = $derived({ rows: counts.rows, rowH: ROW_H, viewportH: viewportH || 600 });
  const drawn = $derived(rowWindow({ ...size, scrollTop }));
  const rows = $derived.by(() => {
    void changed;
    return model ? rowsOf(drawn.first, drawn.last) : [];
  });
  const activeShown = $derived(active >= drawn.first && active < drawn.first + rows.length);

  function rowsOf(start: number, end: number): ErrorRow[] {
    return JSON.parse(model!.rows(start, end)) as ErrorRow[];
  }

  function read() {
    counts = { rows: model!.row_count(), errors: model!.error_count() };
    changed++;
  }

  /** Lets the browser draw what is on screen before work that holds the thread. */
  const painted = () =>
    new Promise<void>((done) => {
      // a hidden tab draws no frames: it need not wait for one
      const late = setTimeout(done, 100);
      requestAnimationFrame(() => {
        clearTimeout(late);
        setTimeout(done);
      });
    });

  onMount(() => {
    const previous = document.activeElement as HTMLElement | null;
    closeButton?.focus();
    const abort = new AbortController();
    void load(abort.signal);
    return () => {
      abort.abort();
      clearTimeout(filterTimer);
      model?.free();
      model = null;
      if (previous?.isConnected) previous.focus();
    };
  });

  async function load(signal: AbortSignal) {
    const fetched = await fetchErrorList(api, database, signal);
    if (signal.aborted) return;
    if ("problem" in fetched) {
      if (fetched.problem === "signed-out") api.onSignedOut();
      else status = fetched.problem;
      return;
    }
    await painted();
    if (signal.aborted) return;
    try {
      // the file is held only until the model has read it
      let bytes: Uint8Array | null = fetched.bytes;
      const made = await createErrorListModel(() => {
        const file = bytes!;
        bytes = null;
        return file;
      }, signal);
      if (!made) return;
      // closed between the model being made and this line running
      if (signal.aborted) return made.free();
      model = made;
      // what was typed meanwhile
      if (filter) dispatch({ SetFilter: { text: filter } });
      else read();
      status = "ready";
    } catch {
      if (!signal.aborted) status = "damaged";
    }
  }

  function dispatch(event: unknown) {
    model!.dispatch(JSON.stringify(event));
    read();
  }

  function applyFilter() {
    clearTimeout(filterTimer);
    if (!model) return;
    // ids from before a new grouping name nothing: the keys start over at the top
    active = 0;
    scrollTop = 0;
    if (scroller) scroller.scrollTop = 0;
    dispatch({ SetFilter: { text: filter } });
  }

  function filtered() {
    clearTimeout(filterTimer);
    filterTimer = window.setTimeout(applyFilter, FILTER_MS);
  }

  const openable = (row: ErrorRow) => row.kind !== "Path";

  async function toggle(row: ErrorRow, index: number) {
    active = index;
    if (!openable(row)) return;
    // Above the height the spacer may have, a px of scrolling stands for more or fewer
    // rows once their number changes: the list's own position is what is kept.
    const offset = offsetAt(scrollTop, size);
    dispatch({ Toggle: { id: row.id } });
    scrollTop = scrollTopAt(offset, size);
    // the spacer has its new height before the scroller is told
    await tick();
    if (scroller) scroller.scrollTop = scrollTop;
  }

  /** Makes `index` the active row and scrolls it into view. */
  async function goTo(index: number) {
    active = Math.max(0, Math.min(index, counts.rows - 1));
    if (!scroller) return;
    const page = size.viewportH;
    const top = scrollTopOf(active, size);
    const bottom = scrollTopOf(Math.max(0, active + 1 - Math.floor(page / ROW_H)), size);
    if (scroller.scrollTop > top) scroller.scrollTop = top;
    else if (scroller.scrollTop < bottom) scroller.scrollTop = bottom;
    scrollTop = scroller.scrollTop;
    await tick();
  }

  /** The nearest row above `index` that is less deep. */
  function parentOf(index: number, depth: number): number {
    for (let end = index; end > 0; end -= 500) {
      const start = Math.max(0, end - 500);
      const above = rowsOf(start, end);
      for (let i = above.length - 1; i >= 0; i--) if (above[i]!.depth < depth) return start + i;
    }
    return index;
  }

  function treeKeys(e: KeyboardEvent) {
    if (!model || counts.rows === 0 || e.altKey || e.ctrlKey || e.metaKey) return;
    const row = rowsOf(active, active + 1)[0]!;
    const page = Math.max(1, Math.floor(size.viewportH / ROW_H) - 1);
    const moves: Record<string, number> = { ArrowDown: active + 1, ArrowUp: active - 1, PageDown: active + page, PageUp: active - page, Home: 0, End: counts.rows - 1 };
    if (e.key in moves) void goTo(moves[e.key]!);
    else if (["Enter", " ", "ArrowRight", "ArrowLeft"].includes(e.key)) {
      // the row acted on is on screen, also after the list was scrolled away from it
      void goTo(active);
      if (e.key === "Enter" || e.key === " ") void toggle(row, active);
      else if (e.key === "ArrowRight") {
        if (openable(row) && !row.open) void toggle(row, active);
        else if (row.open) void goTo(active + 1);
      } else if (row.open) void toggle(row, active);
      else void goTo(parentOf(active, row.depth));
    } else return;
    e.preventDefault();
  }

  async function copyAll() {
    showCopyToast(await copyText(model!.copy_all()));
  }

  // Caught on the way down: the Settings dialog under this one listens on the window too, and must not see these keys.
  function keys(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onclose();
    } else if (e.key === "Tab" && dialog) {
      e.stopPropagation();
      const items = [...dialog.querySelectorAll<HTMLElement>("button, input, [tabindex='0']")].filter((el) => !el.hasAttribute("disabled"));
      const first = items[0]!;
      const last = items[items.length - 1]!;
      const at = document.activeElement;
      const inside = !!at && dialog.contains(at);
      if (e.shiftKey && (!inside || at === first || at === dialog)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && (!inside || at === last)) {
        e.preventDefault();
        first.focus();
      }
    }
  }

  /** A line break in a name is written out, as "Copy all" does: a row is one line. */
  const oneLine = (text: string) => text.replaceAll("\n", "\\n").replaceAll("\r", "\\r");

  const rowName = (row: ErrorRow) =>
    row.kind === "Path" ? oneLine(`${row.path}: ${row.message}`) : `${oneLine(row.label)}, ${t("ui-error-list-count", { count: row.count })}`;

  /** A click closes only when it began on the backdrop too: a drag from the filter ending there does not. */
  let downOnBackdrop = false;
</script>

<svelte:window onkeydowncapture={keys} />

<!-- svelte-ignore a11y_click_events_have_key_events: Escape closes it -->
<div
  class="modal-backdrop"
  role="presentation"
  onpointerdown={(e) => (downOnBackdrop = e.target === e.currentTarget)}
  onclick={(e) => {
    const close = downOnBackdrop && e.target === e.currentTarget;
    downOnBackdrop = false;
    if (close) onclose();
  }}
>
  <div bind:this={dialog} class="error-list" role="dialog" aria-modal="true" aria-labelledby="{id}-title" tabindex="-1">
    <header class="settings-bar">
      <h1 id="{id}-title">{t("ui-error-list-title", { database })}</h1>
      <button type="button" bind:this={closeButton} aria-label={t("ui-close")} onclick={onclose}>×</button>
    </header>
    <div class="error-list-tools">
      <input type="search" bind:value={filter} aria-label={t("ui-error-list-filter")} placeholder={t("ui-error-list-filter")} oninput={filtered} onkeydown={(e) => e.key === "Enter" && applyFilter()} />
      <span class="error-list-count muted" role="status">{status === "ready" ? t("ui-error-list-count", { count: counts.errors }) : ""}</span>
      <button type="button" class="accent" disabled={status !== "ready" || counts.errors === 0} onclick={copyAll}>{t("ui-error-list-copy-all")}</button>
    </div>
    <div class="error-list-body">
      {#if status === "loading"}
        <p class="muted" role="status">{t("ui-error-list-loading")}</p>
      {:else if status !== "ready"}
        <p class="query-error" role="alert">{t(`ui-error-list-${status}`)}</p>
      {:else if counts.rows === 0}
        <p class="muted" role="status">{t("ui-error-list-no-match")}</p>
      {:else}
        <!-- svelte-ignore a11y_click_events_have_key_events: the tree takes the keys for its rows -->
        <div
          bind:this={scroller}
          bind:clientHeight={viewportH}
          class="error-list-rows"
          role="tree"
          tabindex="0"
          aria-label={t("ui-error-list-title", { database })}
          aria-activedescendant={activeShown ? `${id}-row-${active}` : undefined}
          onscroll={() => (scrollTop = scroller!.scrollTop)}
          onkeydown={treeKeys}
        >
          <div role="presentation" class="error-list-spacer" style:height="{drawn.height}px">
            <div role="presentation" class="error-list-window" style:transform="translateY({drawn.top}px)">
              {#each rows as row, i (row.id)}
                {@const index = drawn.first + i}
                <!-- svelte-ignore a11y_interactive_supports_focus: the tree holds the focus (aria-activedescendant) -->
                <div
                  id="{id}-row-{index}"
                  class="error-list-row"
                  class:active={index === active}
                  class:openable={openable(row)}
                  role="treeitem"
                  aria-level={row.depth + 1}
                  aria-expanded={openable(row) ? row.open : undefined}
                  aria-selected={index === active}
                  aria-label={rowName(row)}
                  title={row.kind === "Group" ? row.message : `${row.path}\n${row.message}`}
                  style:height="{ROW_H}px"
                  style:--depth={Math.min(row.depth, 10)}
                  onclick={() => void toggle(row, index)}
                >
                  <span class="arrow" aria-hidden="true">{openable(row) ? (row.open ? "▾" : "▸") : ""}</span>
                  {#if row.kind === "Group"}
                    <strong class="label">{oneLine(row.label)}</strong>
                  {:else}
                    {@const [head, tail] = splitPath(oneLine(row.label))}
                    <span class="label path"><span class="head" class:long={head.length > 6}>{head}</span><span class="tail">{tail}</span></span>
                  {/if}
                  {#if openable(row)}<span class="count">{new Intl.NumberFormat(page.language).format(row.count)}</span>{/if}
                </div>
              {/each}
            </div>
          </div>
        </div>
      {/if}
    </div>
  </div>
</div>
