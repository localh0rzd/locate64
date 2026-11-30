<script lang="ts">
  import { t } from "../lib/i18n.svelte";
  import type { ModelEvent, ViewMode, ViewState } from "../lib/types";

  let { view, send }: { view: ViewState; send: (e: ModelEvent) => void } = $props();
  const modes: ViewMode[] = ["details", "list", "thumbnails"];
</script>

<div class="toolbar">
  <button type="button" aria-pressed={!view.sidebar.collapsed} title="Ctrl+B" onclick={() => send("SidebarToggled")}>☰ {t("ui-sidebar")}</button>
  <div class="segmented" role="group" aria-label={t("ui-view")}>
    {#each modes as mode (mode)}
      <button type="button" aria-pressed={view.view_mode === mode} onclick={() => send({ ViewSwitched: mode })}>{t(`ui-${mode}`)}</button>
    {/each}
  </div>
  {#if view.thumbnail_size !== null}
    <input
      type="range"
      aria-label={t("ui-thumbnails")}
      min="48"
      max="320"
      value={view.thumbnail_size}
      onchange={(e) => send({ ThumbnailSizeChanged: Number(e.currentTarget.value) })}
    />
  {/if}
  <span class="spacer"></span>
  <button type="button" aria-pressed={view.preview_open} title="Space" onclick={() => send("PreviewToggled")}>{t("ui-preview")}</button>
</div>
