<script lang="ts">
  import { t, m } from "../lib/i18n.svelte";
  import type { ChipView, Message, ModelEvent } from "../lib/types";

  let {
    chips,
    filterMenu,
    notice,
    phone,
    send,
  }: { chips: ChipView[]; filterMenu: string[]; notice: Message | null; phone: boolean; send: (e: ModelEvent) => void } = $props();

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
    class:popover={!phone}
    onsubmit={(e) => {
      e.preventDefault();
      apply(chip);
    }}
  >
    <input aria-label={t(`ui-chip-${chip}`)} bind:value={draft} />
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
  <ul role="menu" class="menu chip-menu" class:popover={!phone}>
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

<!-- On a desktop the editor and the menu open under their own chip. On a phone the row scrolls
     sideways, which would clip them, so they open in the flow below it. -->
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
      {#if !phone && editing === c.chip}{@render editor(c.chip)}{/if}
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
      {#if !phone && menuOpen}{@render menu()}{/if}
    </span>
  {/if}
  {#if notice}<span class="chip-notice" role="status">{m(notice)}</span>{/if}
</div>
{#if phone && editing !== null && chips.some((c) => c.chip === editing)}{@render editor(editing)}{/if}
{#if phone && menuOpen}{@render menu()}{/if}
