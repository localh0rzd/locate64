<script lang="ts">
  import { onDestroy, onMount, untrack } from "svelte";
  import { t } from "../lib/i18n.svelte";

  // The bundled pdf.js (an npm dependency, served from the Server's own
  // assets: no CDN). Its worker is a module worker from the same origin; the
  // CSP has no `worker-src`, which falls back to `script-src 'self'`. pdfjs-dist 6
  // has no `isEvalSupported` option (it never uses eval). One page at a time,
  // drawn into a canvas (no text or annotation layer, so no pdf.js styles are
  // needed). The Preview pane mounts one viewer per PDF, so `url` is read once.
  let { url }: { url: string } = $props();
  const source = untrack(() => url);

  let canvas = $state<HTMLCanvasElement | null>(null);
  let box = $state<HTMLElement | null>(null);
  let page = $state(1);
  let pages = $state(0);
  let failed = $state(false);

  let doc: import("pdfjs-dist").PDFDocumentProxy | null = null;
  let loading: import("pdfjs-dist").PDFDocumentLoadingTask | null = null;
  let task: import("pdfjs-dist").RenderTask | null = null;
  let destroyed = false;

  async function open() {
    try {
      const pdfjs = await import("pdfjs-dist");
      const { default: workerUrl } = await import("pdfjs-dist/build/pdf.worker.min.mjs?url");
      pdfjs.GlobalWorkerOptions.workerSrc = new URL(workerUrl, document.baseURI).toString();
      loading = pdfjs.getDocument({ url: source, withCredentials: true });
      const opened = await loading.promise;
      if (destroyed) return void loading.destroy();
      doc = opened;
      pages = opened.numPages;
    } catch {
      failed = true;
    }
  }

  // One draw at a time on the one canvas: a quick Next click waits for the one before.
  let queue: Promise<void> = Promise.resolve();
  function draw(n: number) {
    queue = queue.then(() => drawNow(n));
  }

  async function drawNow(n: number) {
    if (!doc || !canvas || destroyed) return;
    try {
      const p = await doc.getPage(n);
      const unscaled = p.getViewport({ scale: 1 });
      const available = box?.clientWidth || unscaled.width;
      const scale = Math.min(available / unscaled.width, 3) || 1;
      const ratio = window.devicePixelRatio || 1;
      const viewport = p.getViewport({ scale: scale * ratio });
      canvas.width = Math.floor(viewport.width);
      canvas.height = Math.floor(viewport.height);
      canvas.style.width = `${Math.floor(viewport.width / ratio)}px`;
      task = p.render({ canvas, viewport });
      await task.promise;
    } catch (e) {
      if ((e as { name?: string })?.name !== "RenderingCancelledException") failed = true;
    }
  }

  onMount(open);

  $effect(() => {
    if (pages > 0) draw(page);
  });

  onDestroy(() => {
    destroyed = true;
    task?.cancel();
    void loading?.destroy();
  });
</script>

<div class="pdf" bind:this={box}>
  {#if failed}
    <p class="muted">{t("ui-preview-pdf-failed")}</p>
  {:else}
    <div class="pdf-bar">
      <button type="button" disabled={page <= 1} onclick={() => (page -= 1)} aria-label={t("ui-preview-pdf-prev")}>‹</button>
      <span class="pdf-page">{pages ? t("ui-preview-pdf-page", { page, pages }) : t("ui-preview-loading")}</span>
      <button type="button" disabled={page >= pages} onclick={() => (page += 1)} aria-label={t("ui-preview-pdf-next")}>›</button>
    </div>
    <canvas class="pdf-canvas" bind:this={canvas}></canvas>
  {/if}
</div>
