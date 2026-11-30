<script lang="ts">
  import { untrack } from "svelte";
  import { formatDate } from "../lib/format";
  import type { PreviewDescriptor } from "../lib/host";
  import { page, t } from "../lib/i18n.svelte";
  import type { ModelEvent, Row, ViewState } from "../lib/types";

  let {
    view,
    send,
    load,
    resolve,
  }: {
    view: ViewState;
    send: (e: ModelEvent) => void;
    load: (row: Row, signal: AbortSignal) => Promise<PreviewDescriptor>;
    resolve: (url: string) => string;
  } = $props();

  const row: Row | null = $derived(view.preview_target);
  let descriptor = $state<PreviewDescriptor | null>(null);
  let width = $state<number | null>(null);

  // The Preview of the focused Hit, from the Server's preview endpoint.
  // Only a different Hit reloads the preview, not every new view of the same one.
  const targetKey = $derived(row ? `${row.source}\u0000${row.hit.path}` : null);
  $effect(() => {
    descriptor = null;
    const target = targetKey === null ? null : untrack(() => view.preview_target);
    if (!target) return;
    const controller = new AbortController();
    load(target, controller.signal).then((d) => !controller.signal.aborted && (descriptor = d));
    return () => controller.abort();
  });

  function startResize(e: PointerEvent) {
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    const startX = e.clientX;
    const startW = width ?? view.preview_width;
    const move = (ev: PointerEvent) => (width = startW + (startX - ev.clientX));
    const up = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      if (width !== null) send({ PreviewWidthChanged: Math.round(width) });
      width = null;
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
  }
</script>

<aside class="preview" class:in-sheet={view.phone} aria-label={view.phone ? undefined : t("ui-preview")} style:width={view.phone ? undefined : `${width ?? view.preview_width}px`}>
  {#if !view.phone}<div class="resize-handle" role="separator" aria-orientation="vertical" onpointerdown={startResize}></div>{/if}
  {#if row}
    <h2 class="preview-name">{row.hit.name}</h2>
    <p class="preview-path">{row.path}</p>
    <p class="preview-meta">
      {#if row.display.size}{row.display.size} · {/if}{formatDate(page.language, row.hit.mtime)}
    </p>
    {#if descriptor?.kind === "text"}
      <pre class="preview-text">{descriptor.text}</pre>
    {:else if descriptor?.kind === "image" && descriptor.content_url}
      <img class="preview-image" src={resolve(descriptor.content_url)} alt={row.hit.name} />
    {/if}
  {:else}
    <p class="muted">{t("ui-preview-none")}</p>
  {/if}
</aside>
