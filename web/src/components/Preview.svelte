<script lang="ts">
  import { untrack } from "svelte";
  import { databasePath } from "../lib/base";
  import { formatDate } from "../lib/format";
  import type { PreviewDescriptor } from "../lib/host";
  import { page, t } from "../lib/i18n.svelte";
  import PdfViewer from "./PdfViewer.svelte";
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

  // Everything but a folder (and an Entry with no bytes to offer) can be downloaded.
  const downloadable = $derived(
    descriptor !== null &&
      descriptor.kind !== "folder" &&
      (descriptor.kind !== "none" || descriptor.reason === "binary" || (descriptor.reason ?? "").startsWith("archive_")),
  );
  const downloadUrl = $derived(
    row ? resolve(databasePath(row.source, "content", row.hit.path, "&download=1")) : "",
  );
  const reasonText = (reason: string | undefined, seconds = 0) => {
    const id = `ui-preview-reason-${reason}`;
    const known = t(id, { seconds });
    return known === id ? t("ui-preview-reason-other") : known;
  };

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
    {#if descriptor === null}
      <p class="muted">{t("ui-preview-loading")}</p>
    {:else if descriptor.kind === "text"}
      <pre class="preview-text">{descriptor.text}</pre>
      {#if descriptor.truncated}<p class="muted">{t("ui-preview-truncated")}</p>{/if}
    {:else if descriptor.kind === "image" && descriptor.content_url}
      <img class="preview-image" src={resolve(descriptor.content_url)} alt={row.hit.name} />
    {:else if descriptor.kind === "pdf" && descriptor.content_url}
      <PdfViewer url={resolve(descriptor.content_url)} />
    {:else if descriptor.kind === "audio" && descriptor.content_url}
      <audio class="preview-media" controls preload="metadata" src={resolve(descriptor.content_url)}></audio>
    {:else if descriptor.kind === "video" && descriptor.content_url}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video class="preview-media" controls preload="metadata" src={resolve(descriptor.content_url)}></video>
    {:else if descriptor.kind === "archive"}
      <table class="preview-archive">
        <thead>
          <tr><th>{t("ui-preview-archive-name")}</th><th>{t("ui-preview-archive-size")}</th><th>{t("ui-preview-archive-date")}</th></tr>
        </thead>
        <tbody>
          {#each descriptor.entries ?? [] as entry}
            <tr>
              <td>{entry.name}</td>
              <td>{entry.is_dir ? "" : t("ui-bytes", { size: entry.size })}</td>
              <td>{entry.mtime === null ? "" : formatDate(page.language, entry.mtime)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if descriptor.truncated}
        <p class="muted">{t(descriptor.remaining_exact === false ? "ui-preview-archive-more-atleast" : "ui-preview-archive-more", { count: descriptor.remaining ?? 0 })}</p>
      {/if}
    {:else if descriptor.kind === "folder"}
      <p class="preview-folder">{t("ui-preview-folder", { count: descriptor.entry_count ?? 0, size: descriptor.folder_size ?? 0 })}</p>
      <p class="muted">{t("ui-preview-folder-download")}</p>
    {:else}
      <p class="muted">{reasonText(descriptor.reason, descriptor.retry_after)}</p>
    {/if}
    {#if downloadable}
      <p><a class="preview-download" href={downloadUrl} download={row.hit.name}>{t("ui-Download")}</a></p>
    {/if}
  {:else}
    <p class="muted">{t("ui-preview-none")}</p>
  {/if}
</aside>
