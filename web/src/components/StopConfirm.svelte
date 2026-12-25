<script lang="ts">
  import { tick } from "svelte";
  import { t } from "../lib/i18n.svelte";

  /** The confirmation of a Stop the model asked for: Stop, or Keep running (also Escape). */
  let { name, onstop, onkeep }: { name: string; onstop: () => void; onkeep: () => void } = $props();

  const id = $props.id();
  let dialog: HTMLElement | undefined = $state();

  $effect(() => {
    // the dialog opens on the safe answer
    void tick().then(() => dialog?.querySelector<HTMLElement>("[data-keep]")?.focus());
  });

  function keydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onkeep();
    }
  }
</script>

<div bind:this={dialog} class="inline-confirm" role="alertdialog" aria-label={t("ui-admin-db-stop-of", { name })} aria-describedby="{id}-text" tabindex="-1" onkeydown={keydown}>
  <span id="{id}-text">{t("ui-admin-db-stop-confirm", { name })}</span>
  <button type="button" class="accent" onclick={onstop}>{t("ui-admin-db-stop")}</button>
  <button type="button" data-keep onclick={onkeep}>{t("ui-admin-db-keep-running")}</button>
</div>
