<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { databasePath } from "../lib/base";
  import type { PreviewDescriptor } from "../lib/host";
  import { t } from "../lib/i18n.svelte";
  import type { Row } from "../lib/types";
  import { viewerKind } from "../lib/viewer";

  // The Viewer: the focused Hit's picture or video, as large as the window allows, in a dialog over the
  // window. It shows whatever Hit is focused; Previous and Next move the focus (the page's `onstep`), so the
  // list behind follows and closing leaves the focus on the Hit seen last.
  let {
    row,
    position,
    total,
    canPrevious,
    canNext,
    onstep,
    onclose,
    load,
    resolve,
  }: {
    /** The focused Hit, or `null` while the focus is on its way to the next one the Viewer can show. */
    row: Row | null;
    /** The focused Hit's row number among all the rows, from 1. */
    position: number | null;
    total: number;
    canPrevious: boolean;
    canNext: boolean;
    onstep: (step: 1 | -1) => void;
    onclose: () => void;
    load: (row: Row, signal: AbortSignal) => Promise<PreviewDescriptor>;
    resolve: (url: string) => string;
  } = $props();

  let element: HTMLElement | undefined = $state();
  const titleId = $props.id();

  const kind = $derived(row ? viewerKind(row) : null);
  let descriptor = $state<PreviewDescriptor | null>(null);
  // the picture or video has arrived (or failed): the spinner goes
  let ready = $state(false);
  let failed = $state(false);
  // Fit (the whole picture in the window) or the picture's own size, scrolled
  let actualSize = $state(false);

  // While the results come in, every view brings the same Hit as a new row (and the page's `load` anew): only
  // another Hit starts over, or the picture would go blank and load again with each one.
  const key = $derived(row ? `${row.source}\u0000${row.hit.path}` : null);
  $effect(() => {
    void key;
    return untrack(() => {
      descriptor = null;
      ready = false;
      failed = false;
      actualSize = false;
      const target = row;
      if (!target || !viewerKind(target)) return;
      const controller = new AbortController();
      load(target, controller.signal).then((d) => !controller.signal.aborted && (descriptor = d));
      return () => controller.abort();
    });
  });

  const contentUrl = $derived(descriptor?.content_url && descriptor.kind === kind ? resolve(descriptor.content_url) : null);
  const downloadUrl = $derived(row ? resolve(databasePath(row.source, "content", row.hit.path, "&download=1")) : "");
  const reason = $derived.by(() => {
    if (!row) return null;
    if (!kind) return t("ui-viewer-cannot-show");
    if (failed) return t("ui-viewer-failed");
    if (descriptor && !contentUrl) {
      const id = `ui-preview-reason-${descriptor.reason}`;
      const known = t(id, { seconds: descriptor.retry_after ?? 0 });
      return known === id ? t("ui-viewer-cannot-show") : known;
    }
    return null;
  });
  const loading = $derived(row === null || (reason === null && !ready));

  onMount(() => {
    element?.focus();
  });

  function go(direction: 1 | -1) {
    onstep(direction);
    setTimeout(() => {
      if (element && !element.contains(document.activeElement)) element.focus();
    }, 0);
  }

  /** A key the Viewer handles itself: those of a video's own controls stay the video's. */
  function keydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.isComposing) return;
    if (e.key === "Tab") return trap(e);
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const onMedia = (e.target as Element | null)?.closest("video, input, select, textarea");
    let handled = true;
    if (e.key === "Escape") onclose();
    else if (e.key === "ArrowLeft" && !onMedia) canPrevious && go(-1);
    else if (e.key === "ArrowRight" && !onMedia) canNext && go(1);
    else if (e.key === "ArrowUp" || e.key === "PageUp") canPrevious && go(-1);
    else if (e.key === "ArrowDown" || e.key === "PageDown") canNext && go(1);
    else handled = false;
    if (handled) {
      e.preventDefault();
      e.stopPropagation();
    }
  }

  // Tab stays inside the Viewer while it is open.
  function trap(e: KeyboardEvent) {
    if (!element) return;
    const items = [...element.querySelectorAll<HTMLElement>("button, a[href], video[controls], [tabindex]:not([tabindex='-1'])")].filter((el) => !el.hasAttribute("disabled"));
    if (items.length === 0) return e.preventDefault();
    const first = items[0]!;
    const last = items[items.length - 1]!;
    const active = document.activeElement;
    if (!element.contains(active)) {
      e.preventDefault();
      (e.shiftKey ? last : first).focus();
    } else if (e.shiftKey && (active === first || active === element)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && active === last) {
      e.preventDefault();
      first.focus();
    }
  }

  // A swipe across the picture goes to the next or previous Hit (on a touch screen; a mouse drags nothing).
  const SWIPE_PX = 48;
  let swipeFrom: { x: number; y: number; id: number } | null = null;
  // the click that ends a swipe or a drag neither zooms nor closes
  let swiped = $state(false);
  // A page pinched in (the browser's own zoom, not the picture's own size) moves under the finger: a drag there pans,
  // in any direction, and goes nowhere. The scale is read again on each press, as a pinch may end without a resize.
  let pinched = $state(false);
  const pinchedIn = () => (window.visualViewport?.scale ?? 1) > 1.01;
  $effect(() => {
    const viewport = window.visualViewport;
    if (!viewport) return;
    const update = () => (pinched = pinchedIn());
    update();
    viewport.addEventListener("resize", update);
    return () => viewport.removeEventListener("resize", update);
  });
  // A click on the picture switches between Fit and its own size.
  function zoomClick() {
    if (swiped) {
      swiped = false;
      return;
    }
    actualSize = !actualSize;
  }

  // At its own size a picture larger than the window moves with the mouse held down on it (a finger scrolls it as it is).
  const DRAG_PX = 4;
  let stage: HTMLElement | undefined = $state();
  let pannable = $state(false);
  let panFrom: { x: number; y: number; left: number; top: number; id: number } | null = $state(null);
  function measure() {
    pannable = !!stage && actualSize && (stage.scrollWidth > stage.clientWidth || stage.scrollHeight > stage.clientHeight);
  }
  $effect(() => {
    void actualSize;
    void ready;
    // after the layout of the new size
    const frame = requestAnimationFrame(measure);
    return () => cancelAnimationFrame(frame);
  });
  function panMove(e: PointerEvent) {
    if (!panFrom || e.pointerId !== panFrom.id || !stage) return;
    const dx = e.clientX - panFrom.x;
    const dy = e.clientY - panFrom.y;
    if (!swiped && Math.hypot(dx, dy) < DRAG_PX) return;
    swiped = true;
    stage.scrollLeft = panFrom.left - dx;
    stage.scrollTop = panFrom.top - dy;
  }
  function panEnd(e: PointerEvent) {
    if (panFrom && e.pointerId === panFrom.id) panFrom = null;
  }

  // where the press began: with the pointer captured by the stage while a zoomed-in picture may be dragged, the
  // browser sends the click that ends a press on the picture to the stage, which must zoom and not close
  let pressedOn: EventTarget | null = null;
  function pointerdown(e: PointerEvent) {
    swiped = false;
    pressedOn = e.target;
    if (e.pointerType === "mouse") {
      if (e.button !== 0 || !pannable || !stage) return;
      // no text or picture selection while dragging
      e.preventDefault();
      panFrom = { x: e.clientX, y: e.clientY, left: stage.scrollLeft, top: stage.scrollTop, id: e.pointerId };
      // the drag goes on when the pointer leaves the window; a pointer the browser no longer tracks just has no capture
      try {
        stage.setPointerCapture(e.pointerId);
      } catch {}
      return;
    }
    // a second finger starts a pinch, not a swipe
    if (swipeFrom) {
      swipeFrom = null;
      return;
    }
    pinched = pinchedIn();
    if (actualSize || pinched) return;
    swipeFrom = { x: e.clientX, y: e.clientY, id: e.pointerId };
  }
  function pointerup(e: PointerEvent) {
    panEnd(e);
    if (!swipeFrom || e.pointerId !== swipeFrom.id) return;
    const dx = e.clientX - swipeFrom.x;
    const dy = e.clientY - swipeFrom.y;
    swipeFrom = null;
    if (pinchedIn()) return;
    if (Math.abs(dx) < SWIPE_PX || Math.abs(dx) < 2 * Math.abs(dy)) return;
    swiped = true;
    if (dx < 0 && canNext) go(1);
    else if (dx > 0 && canPrevious) go(-1);
  }
  // the stage around the picture, not the picture itself: a click there closes, as on the backdrop
  function stageClick(e: MouseEvent) {
    const pressed = pressedOn;
    pressedOn = null;
    if (swiped) {
      swiped = false;
      return;
    }
    if (e.target !== e.currentTarget) return;
    if (pressed instanceof HTMLImageElement && stage?.contains(pressed)) actualSize = !actualSize;
    else onclose();
  }
</script>

<!-- The Viewer is the page's dialog: its keys are taken from the whole window, so Escape closes it wherever the focus went (a button that turned disabled leaves it on the page). -->
<svelte:window onresize={measure} onkeydown={keydown} />

<div
  class="viewer"
  role="dialog"
  aria-modal="true"
  aria-labelledby={titleId}
  tabindex="-1"
  bind:this={element}
>
  <header class="viewer-bar">
    <div class="viewer-title">
      <h2 id={titleId}>{row?.hit.name ?? t("ui-viewer")}</h2>
      {#if position !== null && total > 0}<span class="viewer-position">{t("ui-viewer-position", { index: position, count: total })}</span>{/if}
    </div>
    <div class="viewer-tools">
      {#if kind === "image" && contentUrl && !failed}
        <button
          type="button"
          class="viewer-tool"
          aria-pressed={actualSize}
          title={t(actualSize ? "ui-viewer-fit" : "ui-viewer-actual-size")}
          aria-label={t(actualSize ? "ui-viewer-fit" : "ui-viewer-actual-size")}
          onclick={() => (actualSize = !actualSize)}><span aria-hidden="true">{actualSize ? "⤡" : "1:1"}</span></button
        >
      {/if}
      {#if contentUrl}
        <a class="viewer-tool" href={contentUrl} target="_blank" rel="noopener noreferrer" title={t("ui-viewer-open-tab")} aria-label={t("ui-viewer-open-tab")}
          ><span aria-hidden="true">↗</span></a
        >
      {/if}
      {#if row && kind}
        <a class="viewer-tool" href={downloadUrl} download={row.hit.name} title={t("ui-Download")} aria-label={t("ui-Download")}><span aria-hidden="true">⬇</span></a>
      {/if}
      <button type="button" class="viewer-tool viewer-close" title={t("ui-close")} aria-label={t("ui-close")} onclick={onclose}><span aria-hidden="true">✕</span></button>
    </div>
  </header>

  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div
    class="viewer-stage"
    class:actual={actualSize}
    class:pinched
    class:pannable
    class:panning={panFrom !== null && swiped}
    bind:this={stage}
    onclick={stageClick}
    onpointerdown={pointerdown}
    onpointermove={panMove}
    onpointerup={pointerup}
    onpointercancel={(e) => {
      swipeFrom = null;
      panEnd(e);
    }}
  >
    {#if reason}
      <div class="viewer-message" role="note">
        <p>{reason}</p>
        {#if row && kind}<a class="button" href={downloadUrl} download={row.hit.name}>{t("ui-Download")}</a>{/if}
      </div>
    {:else if contentUrl && kind === "image"}
      {#key contentUrl}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
        <img
          class="viewer-media"
          class:shown={ready}
          src={contentUrl}
          alt={row?.hit.name ?? ""}
          draggable="false"
          onload={() => (ready = true)}
          onerror={() => (failed = true)}
          onclick={zoomClick}
        />
      {/key}
    {:else if contentUrl && kind === "video"}
      {#key contentUrl}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video
          class="viewer-media shown"
          src={contentUrl}
          controls
          autoplay
          playsinline
          preload="metadata"
          onloadedmetadata={() => (ready = true)}
          onerror={() => (failed = true)}
        ></video>
      {/key}
    {/if}
    {#if loading}<span class="viewer-spinner" role="status" aria-label={t("ui-preview-loading")}></span>{/if}
  </div>

  <button type="button" class="viewer-nav viewer-previous" disabled={!canPrevious} title={t("ui-viewer-previous")} aria-label={t("ui-viewer-previous")} onclick={() => go(-1)}
    ><span aria-hidden="true">‹</span></button
  >
  <button type="button" class="viewer-nav viewer-next" disabled={!canNext} title={t("ui-viewer-next")} aria-label={t("ui-viewer-next")} onclick={() => go(1)}
    ><span aria-hidden="true">›</span></button
  >
</div>
