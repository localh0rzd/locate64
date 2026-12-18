<script lang="ts">
  import type { Snippet } from "svelte";
  import { watchMedia, NARROW_TOOLBAR_QUERY } from "../lib/media";
  import { t } from "../lib/i18n.svelte";
  import { resultsBox, tilesPerRow } from "../lib/tile-fit.svelte";
  import type { ModelEvent, ViewMode, ViewState } from "../lib/types";

  let { view, send, query }: { view: ViewState; send: (e: ModelEvent) => void; /** The Query field, which takes the room between the buttons. */ query: Snippet } = $props();
  const modes: ViewMode[] = $derived(view.view_modes);
  // Below 560px the segments are gone; the View menu keeps the modes.
  let narrow = $state(false);
  $effect(() => watchMedia(NARROW_TOOLBAR_QUERY, (matches) => (narrow = matches)));
  // While the slider is dragged only a size that changes how many tiles a row holds is sent: the tiles
  // fill the row, so any other looks the same, and every size sent is stored. The release sends the exact one.
  function sizeDragged(size: number) {
    if (view.thumbnail_size === null) return;
    if (tilesPerRow(resultsBox.width, size) !== tilesPerRow(resultsBox.width, view.thumbnail_size)) send({ ThumbnailSizeChanged: size });
  }
</script>

<div class="toolbar">
  <button type="button" class="pane-toggle" aria-pressed={!view.sidebar.collapsed} title="Ctrl+B" aria-label={t("ui-sidebar")} onclick={() => send("SidebarToggled")}>☰<span class="label"> {t("ui-sidebar")}</span></button>
  <div class="toolbar-query">{@render query()}</div>
  {#if !narrow}
    <div class="segmented" role="group" aria-label={t("ui-view")}>
      {#each modes as mode (mode)}
        <button type="button" aria-pressed={view.view_mode === mode} onclick={() => send({ ViewSwitched: mode })}>{t(`ui-${mode}`)}</button>
      {/each}
    </div>
  {/if}
  <!-- A phone has it in the View menu: here it would take the Query's width. -->
  {#if view.thumbnail_size !== null && !view.phone}
    <input
      type="range"
      aria-label={t("ui-thumbnails")}
      min="48"
      max="320"
      value={view.thumbnail_size}
      oninput={(e) => sizeDragged(Number(e.currentTarget.value))}
      onchange={(e) => send({ ThumbnailSizeChanged: Number(e.currentTarget.value) })}
    />
  {/if}
  <!-- The desktop's toolbar ends with the same two icon buttons. -->
  <button type="button" class="icon-button" aria-pressed={view.preview_open} title={`${t("ui-preview")} (Space)`} aria-label={t("ui-preview")} onclick={() => send("PreviewToggled")}>
    <svg viewBox="0 0 16 16" width="18" height="18" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="2.5" width="12" height="11" rx="2" /><path d="M10 2.5v11" /></svg>
  </button>
  <!-- A phone has Settings in the Tools menu: here it would take the Query's width. -->
  {#if !view.phone}
    <button type="button" class="icon-button" aria-label={t("ui-settings")} title={`${t("ui-settings")} (Ctrl+,)`} onclick={() => send({ MenuAction: "Settings" })}>
      <svg viewBox="0 0 16 16" width="18" height="18" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"><path d="M6.9 1.5h2.2l.35 1.75 1.05.45 1.5-1 1.55 1.55-1 1.5.45 1.05 1.75.35v2.2l-1.75.35-.45 1.05 1 1.5-1.55 1.55-1.5-1-1.05.45-.35 1.75H6.9l-.35-1.75-1.05-.45-1.5 1-1.55-1.55 1-1.5-.45-1.05-1.75-.35V6.9l1.75-.35.45-1.05-1-1.5 1.55-1.55 1.5 1 1.05-.45z" /><circle cx="8" cy="8" r="2.1" /></svg>
    </button>
  {/if}
</div>
