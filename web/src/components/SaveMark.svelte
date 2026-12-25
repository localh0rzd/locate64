<script lang="ts">
  import { getContext } from "svelte";
  import { t } from "../lib/i18n.svelte";
  import { SAVE_MARKS, type SaveMarksContext } from "../lib/save-marks.svelte";

  /**
   * "Saving…" or "✓ Saved" beside what was changed (the parts of the model's mark id). Its room is there also while it
   * says nothing, so that it moves nothing. It is silent to a screen reader: the dialog announces once for all.
   */
  let { parts }: { parts: (string | number)[] } = $props();

  const context = getContext<SaveMarksContext | undefined>(SAVE_MARKS);
  const id = $derived(parts.join("\n"));
  const mark = $derived(context?.of(id));
  const shown = $derived(context?.tracker.shown[id]);
  // A save from before this was drawn has been shown where it was made: drawing it again is not news. (The slack is for
  // a row that comes with its own save.)
  const drawn = Date.now() - 200;
  const saved = $derived(mark?.state === "saved" && shown?.seq === mark.seq && shown.at >= drawn);
</script>

<span class="save-mark" class:saved aria-hidden="true">
  {#if mark?.state === "saving"}{t("ui-settings-saving")}{:else if saved}{#key shown?.seq}<span class="fading">{t("ui-settings-saved")}</span>{/key}{/if}
</span>
