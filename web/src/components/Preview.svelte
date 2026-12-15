<script lang="ts">
  import { untrack } from "svelte";
  import { databasePath } from "../lib/base";
  import { formatDate } from "../lib/format";
  import type { PreviewDescriptor } from "../lib/host";
  import { m, page, t } from "../lib/i18n.svelte";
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
  // A Hit whose content the viewer may not see: the model says why and which action helps; nothing is fetched.
  const locked = $derived(view.preview_lock !== null);
  // The model offers Open in browser for the one selected Hit that has a Web link; the host's `openUrl` is the only gate on the address.
  const webLink = $derived(!!row?.has_web_link && view.actions.some((a) => a.action === "OpenWebLink" && a.enabled));
  const copyWebLink = $derived(!!row?.has_web_link && view.actions.some((a) => a.action === "CopyWebLink" && a.enabled));
  const webFolderLink = $derived(!!row?.has_web_folder_link && view.actions.some((a) => a.action === "OpenWebFolderLink" && a.enabled));
  const copyWebFolderLink = $derived(!!row?.has_web_folder_link && view.actions.some((a) => a.action === "CopyWebFolderLink" && a.enabled));
  // A Hit that carries a Folder size says its own summary: no fetch (the Server may be unreachable, and the Hit already has the figures of the viewer's own view).
  const folderHit = $derived(row !== null && row.hit.type === "dir" && row.hit.folder_size !== null && row.hit.entry_count !== null);
  let descriptor = $state<PreviewDescriptor | null>(null);
  let width = $state<number | null>(null);
  const shown: PreviewDescriptor | null = $derived(
    folderHit && row ? { kind: "folder", entry_count: row.hit.entry_count ?? 0, folder_size: row.hit.folder_size ?? 0 } : descriptor,
  );

  // Everything but a folder (and an Entry with no bytes to offer) can be downloaded.
  const downloadable = $derived(
    shown !== null &&
      shown.kind !== "folder" &&
      (shown.kind !== "none" || shown.reason === "binary" || (shown.reason ?? "").startsWith("archive_")),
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
    const target = targetKey === null || folderHit || locked ? null : untrack(() => view.preview_target);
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
    {#if view.preview_lock}
      <p class="preview-locked" role="note"><span aria-hidden="true">🔒</span> {m(view.preview_lock.reason)}</p>
    {:else if shown === null}
      <p class="muted">{t("ui-preview-loading")}</p>
    {:else if shown.kind === "text"}
      <pre class="preview-text">{shown.text}</pre>
      {#if shown.truncated}<p class="muted">{t("ui-preview-truncated")}</p>{/if}
    {:else if shown.kind === "image" && shown.content_url}
      <img class="preview-image" src={resolve(shown.content_url)} alt={row.hit.name} />
    {:else if shown.kind === "pdf" && shown.content_url}
      <PdfViewer url={resolve(shown.content_url)} />
    {:else if shown.kind === "audio" && shown.content_url}
      <audio class="preview-media" controls preload="metadata" src={resolve(shown.content_url)}></audio>
    {:else if shown.kind === "video" && shown.content_url}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video class="preview-media" controls preload="metadata" src={resolve(shown.content_url)}></video>
    {:else if shown.kind === "archive"}
      <table class="preview-archive">
        <thead>
          <tr><th>{t("ui-preview-archive-name")}</th><th>{t("ui-preview-archive-size")}</th><th>{t("ui-preview-archive-date")}</th></tr>
        </thead>
        <tbody>
          {#each shown.entries ?? [] as entry}
            <tr>
              <td>{entry.name}</td>
              <td>{entry.is_dir ? "" : t("ui-bytes", { size: entry.size })}</td>
              <td>{entry.mtime === null ? "" : formatDate(page.language, entry.mtime)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if shown.truncated}
        <p class="muted">{t(shown.remaining_exact === false ? "ui-preview-archive-more-atleast" : "ui-preview-archive-more", { count: shown.remaining ?? 0 })}</p>
      {/if}
    {:else if shown.kind === "folder"}
      <p class="preview-folder">{t("ui-preview-folder", { count: shown.entry_count ?? 0, size: shown.folder_size ?? 0 })}</p>
      <p class="muted">{t("ui-preview-folder-download")}</p>
    {:else}
      <p class="muted">{reasonText(shown.reason, shown.retry_after)}</p>
    {/if}
    <!-- the actions: one column of equal buttons -->
    <div class="preview-actions">
      {#if view.preview_lock?.sign_in}
        <button type="button" onclick={() => send({ UserMenuItemChosen: { item: "SignIn", server: null } })}><span class="icon" aria-hidden="true">⎆</span>{t("ui-SignIn")}</button>
      {/if}
      {#if !locked && downloadable}
        <a class="preview-download" href={downloadUrl} download={row.hit.name}><span class="icon" aria-hidden="true">⬇</span>{t("ui-Download")}</a>
      {/if}
      {#if webLink}
        <button type="button" class="preview-web-link" onclick={() => send({ ActionInvoked: "OpenWebLink" })}><span class="icon" aria-hidden="true">↗</span>{t("ui-OpenWebLink")}</button>
      {/if}
      {#if copyWebLink}
        <button type="button" class="preview-copy-web-link" onclick={() => send({ ActionInvoked: "CopyWebLink" })}><span class="icon" aria-hidden="true">⧉</span>{t("ui-CopyWebLink")}</button>
      {/if}
      {#if webFolderLink}
        <button type="button" class="preview-web-folder-link" onclick={() => send({ ActionInvoked: "OpenWebFolderLink" })}><span class="icon" aria-hidden="true">↗</span>{t("ui-OpenWebFolderLink")}</button>
      {/if}
      {#if copyWebFolderLink}
        <button type="button" class="preview-copy-web-folder-link" onclick={() => send({ ActionInvoked: "CopyWebFolderLink" })}><span class="icon" aria-hidden="true">⧉</span>{t("ui-CopyWebFolderLink")}</button>
      {/if}
    </div>
  {:else}
    <p class="muted">{t("ui-preview-none")}</p>
  {/if}
</aside>
