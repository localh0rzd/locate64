<script lang="ts">
  import { clamp } from "../lib/clamp";
  import { menuKeys } from "../lib/menu-keys";
  import { scrollHint } from "../lib/scroll-hint";
  import { t, m } from "../lib/i18n.svelte";
  import type { ChipView, Message, ModelEvent } from "../lib/types";

  let {
    chips,
    filterMenu,
    notice,
    send,
  }: { chips: ChipView[]; filterMenu: string[]; notice: Message | null; send: (e: ModelEvent) => void } = $props();

  /** Example values the editor shows while it is empty: the same as `Chip::example` in the core. */
  const examples: Record<string, string> = {
    Type: "file | dir | link",
    Size: ">10M | 1G..4G",
    Modified: "7d | 2024-03 | >2024-01-15",
    Created: "7d | 2024-03 | >2024-01-15",
    Ext: "jpg,png",
    Path: "/srv/media",
    Regex: "^IMG_\\d+\\.jpg$",
  };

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
    menuOpen = false;
    editing = editing === c.chip ? null : c.chip;
    draft = typeof c.state === "object" ? c.state.Set : "";
  }

  function apply(chip: string) {
    send({ ChipSet: { chip, value: draft } });
    editing = null;
  }
</script>

{#snippet editor(chip: string)}
  <form
    class="chip-editor"
    use:clamp
    onsubmit={(e) => {
      e.preventDefault();
      apply(chip);
    }}
  >
    <input aria-label={t(`ui-chip-${chip}`)} placeholder={examples[chip] ?? ""} bind:value={draft} />
    <button type="submit">{t("ui-ok")}</button>
    <button
      type="button"
      onclick={() => {
        send({ ChipCleared: chip });
        editing = null;
      }}>{t("ui-clear")}</button
    >
  </form>
{/snippet}

{#snippet menu()}
  <ul role="menu" class="menu chip-menu" use:clamp use:menuKeys={() => (menuOpen = false)}>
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
{/snippet}

<!-- The row scrolls sideways, which would clip an editor or menu inside it: they hang from the row instead. -->
<div class="chip-row">
  <div class="chips" role="group" aria-label={t("ui-filters")} use:scrollHint>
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
        
      </span>
    {/each}
    {#if filterMenu.length > 0}
      <span class="chip-wrap">
        <button
          type="button"
          class="chip add"
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          onclick={() => {
            editing = null;
            menuOpen = !menuOpen;
          }}>{t("ui-add-filter")}</button
        >
        
      </span>
    {/if}
    {#if notice}<span class="chip-notice" role="status">{m(notice)}</span>{/if}
  </div>
  {#if editing !== null && chips.some((c) => c.chip === editing)}{@render editor(editing)}{/if}
  {#if menuOpen}{@render menu()}{/if}
</div>
