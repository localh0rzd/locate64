<script lang="ts">
  import { onDestroy, tick } from "svelte";
  import { t } from "../lib/i18n.svelte";
  import type { SearchLocallyView } from "../lib/types";

  type Confirmation = NonNullable<SearchLocallyView["confirmation"]>;

  /**
   * The question the model asked before it syncs a Database for local search: the Export size, what is stored already,
   * the metered warning, a failed lookup. It opens on the safe answer (Cancel); Escape declines; closing gives the focus
   * back to the toggle it came from.
   */
  let {
    name,
    confirmation,
    onconfirm,
    ondecline,
    onretry,
    opener,
  }: { name: string; confirmation: Confirmation; onconfirm: () => void; ondecline: () => void; onretry: () => void; opener: () => HTMLElement | null } = $props();

  const id = $props.id();
  let dialog: HTMLElement | undefined = $state();
  const known = $derived(confirmation.export_size !== null && !confirmation.lookup_failed);

  // On open the focus goes to Cancel, the safe answer. After that, when what the dialog shows changes (Try again goes away once
  // the size is known) and the focus fell to the page, it goes to Cancel again; focus the person put elsewhere is left alone.
  let opened = false;
  $effect(() => {
    void known;
    void tick().then(() => {
      if (!dialog) return;
      const active = document.activeElement;
      if (opened && active !== null && active !== document.body) return;
      opened = true;
      dialog.querySelector<HTMLElement>("[data-cancel]")?.focus();
    });
  });
  onDestroy(() => opener()?.focus());

  function keydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      ondecline();
    }
  }
</script>

<div bind:this={dialog} role="alertdialog" class="sync-confirm" aria-label={t("ui-search-locally-title", { name })} aria-describedby="{id}-text" tabindex="-1" onkeydown={keydown}>
  <span id="{id}-text" aria-live="polite">
    {#if confirmation.lookup_failed}
      {t("ui-search-locally-lookup-failed")}
    {:else if confirmation.export_size === null}
      {t("ui-search-locally-looking-up")}
    {:else}
      {t("ui-search-locally-size", { bytes: confirmation.export_size })}
      {#if confirmation.stored_bytes}{t("ui-search-locally-stored", { bytes: confirmation.stored_bytes })}{/if}
    {/if}
    {#if confirmation.metered}<strong class="metered-warning">{t("ui-search-locally-metered")}</strong>{/if}
  </span>
  {#if !known}
    <!-- stays while the lookup runs, so that the focus is not lost when it fails and is tried again -->
    <button type="button" aria-disabled={!confirmation.lookup_failed} onclick={() => confirmation.lookup_failed && onretry()}>{t("ui-search-locally-retry")}</button>
  {/if}
  <button type="button" class="accent" disabled={!known} onclick={onconfirm}>{t("ui-search-locally-sync")}</button>
  <button type="button" data-cancel onclick={ondecline}>{t("ui-search-locally-cancel")}</button>
</div>
