<script lang="ts">
  import { t, m } from "../lib/i18n.svelte";
  import type { ChipView, Message, ModelEvent } from "../lib/types";

  let {
    chips,
    filterMenu,
    notice,
    send,
  }: { chips: ChipView[]; filterMenu: string[]; notice: Message | null; send: (e: ModelEvent) => void } = $props();

  let editing = $state<string | null>(null);
  let draft = $state("");
  let menuOpen = $state(false);

  function label(c: ChipView): string {
    const name = t(`ui-chip-${c.chip}`);
    if (c.state === "Unset") return name;
    if (c.state === "Custom") return `${name}: ${t("ui-chip-custom")}`;
    return `${name}: ${c.state.Set}`;
  }

  function edit(c: ChipView) {
    editing = editing === c.chip ? null : c.chip;
    draft = typeof c.state === "object" ? c.state.Set : "";
  }

  function apply(chip: string) {
    send({ ChipSet: { chip, value: draft } });
    editing = null;
  }
</script>

<div class="chips" role="group" aria-label={t("ui-filters")}>
  {#each chips as c (c.chip)}
    <span class="chip-wrap">
      <button
        type="button"
        class="chip"
        class:set={typeof c.state === "object"}
        class:custom={c.state === "Custom"}
        aria-expanded={editing === c.chip}
        onclick={() => edit(c)}>{label(c)}</button
      >
      {#if editing === c.chip}
        <form
          class="chip-editor popover"
          onsubmit={(e) => {
            e.preventDefault();
            apply(c.chip);
          }}
        >
          <input aria-label={t(`ui-chip-${c.chip}`)} bind:value={draft} />
          <button type="submit">{t("ui-ok")}</button>
          <button
            type="button"
            onclick={() => {
              send({ ChipCleared: c.chip });
              editing = null;
            }}>{t("ui-clear")}</button
          >
        </form>
      {/if}
    </span>
  {/each}
  {#if filterMenu.length > 0}
    <span class="chip-wrap">
      <button type="button" class="chip add" aria-haspopup="menu" aria-expanded={menuOpen} onclick={() => (menuOpen = !menuOpen)}
        >{t("ui-add-filter")}</button
      >
      {#if menuOpen}
        <ul role="menu" class="menu popover">
          {#each filterMenu as chip (chip)}
            <li role="none">
              <button
                type="button"
                role="menuitem"
                onclick={() => {
                  menuOpen = false;
                  send({ FilterChipAdded: chip });
                }}>{t(`ui-chip-${chip}`)}</button
              >
            </li>
          {/each}
        </ul>
      {/if}
    </span>
  {/if}
  {#if notice}<span class="chip-notice" role="status">{m(notice)}</span>{/if}
</div>
