<script lang="ts">
  import type { Snippet } from "svelte";
  import { watchMedia, NARROW_TOOLBAR_QUERY } from "../lib/media";
  import { t } from "../lib/i18n.svelte";
  import type { ModelEvent, ViewMode, ViewState } from "../lib/types";

  let { view, send, query }: { view: ViewState; send: (e: ModelEvent) => void; /** The Query field, which takes the room between the buttons. */ query: Snippet } = $props();
  const modes: ViewMode[] = $derived(view.view_modes);
  // Below 560px the segments are gone; the View menu keeps the modes.
  let narrow = $state(false);
  $effect(() => watchMedia(NARROW_TOOLBAR_QUERY, (matches) => (narrow = matches)));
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
      onchange={(e) => send({ ThumbnailSizeChanged: Number(e.currentTarget.value) })}
    />
  {/if}
  <button type="button" class="pane-toggle" aria-pressed={view.preview_open} title="Space" aria-label={t("ui-preview")} onclick={() => send("PreviewToggled")}><span class="icon" aria-hidden="true">▤</span><span class="label"> {t("ui-preview")}</span></button>
</div>
