<script lang="ts">
  import { onMount } from "svelte";
  import { m, t } from "../lib/i18n.svelte";
  import type { Message } from "../lib/types";

  /**
   * "Save your changes before closing?", with what is pending (the model's own list, drawn as it is now). The focus goes to
   * Keep editing, the safe answer; Escape is that answer too.
   */
  let {
    question,
    pending,
    onanswer,
  }: { question: Message; pending: Message[]; onanswer: (answer: "Save" | "Discard" | "KeepEditing") => void } = $props();

  const id = $props.id();
  let dialog: HTMLElement | undefined = $state();

  onMount(() => dialog?.querySelector<HTMLElement>("button")?.focus());

  // The keys are the question's: the Settings dialog under it listens on the window and must not see them.
  function keys(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onanswer("KeepEditing");
    } else if (e.key === "Tab" && dialog) {
      e.stopPropagation();
      const items = [...dialog.querySelectorAll<HTMLElement>("button")];
      const at = items.indexOf(document.activeElement as HTMLElement);
      const next = at + (e.shiftKey ? -1 : 1);
      if (at < 0 || next < 0 || next >= items.length) {
        e.preventDefault();
        items[e.shiftKey ? items.length - 1 : 0]!.focus();
      }
    }
  }
</script>

<div class="modal-backdrop" role="presentation">
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions: the dialog's own keys -->
  <div bind:this={dialog} class="modal close-question" role="alertdialog" aria-modal="true" aria-labelledby="{id}-title" aria-describedby="{id}-list" tabindex="-1" onkeydown={keys}>
    <h3 id="{id}-title">{m(question)}</h3>
    <ul id="{id}-list">
      {#each pending as line, i (i)}<li>{m(line)}</li>{/each}
    </ul>
    <div class="modal-buttons">
      <button type="button" onclick={() => onanswer("KeepEditing")}>{t("ui-settings-keep-editing")}</button>
      <button type="button" onclick={() => onanswer("Discard")}>{t("ui-settings-discard")}</button>
      <button type="button" class="accent" onclick={() => onanswer("Save")}>{t("ui-settings-save")}</button>
    </div>
  </div>
</div>
