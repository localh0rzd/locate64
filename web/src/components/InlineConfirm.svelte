<script lang="ts">
  import { tick } from "svelte";
  import { t } from "../lib/i18n.svelte";
  import type { Snippet } from "svelte";

  /** An inline confirmation: the question, a confirming button (red: every one of these destroys something) and Cancel. It opens on Cancel (the safe answer), and Escape cancels it. */
  let { label, confirmLabel, onconfirm, oncancel, children }: {
    label: string;
    confirmLabel: string;
    onconfirm: () => void;
    oncancel: () => void;
    children: Snippet;
  } = $props();

  let dialog: HTMLElement | undefined = $state();

  $effect(() => {
    void tick().then(() => dialog?.querySelector<HTMLElement>("[data-cancel]")?.focus());
  });

  function keydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      oncancel();
    }
  }
</script>

<div bind:this={dialog} class="inline-confirm" role="alertdialog" aria-label={label} tabindex="-1" onkeydown={keydown}>
  {@render children()}
  <button type="button" class="danger" onclick={onconfirm}>{confirmLabel}</button>
  <button type="button" data-cancel onclick={oncancel}>{t("ui-cancel")}</button>
</div>
