<script lang="ts">
  import { tick } from "svelte";
  import { t } from "../lib/i18n.svelte";
  import type { ModelEvent } from "../lib/types";

  let { send, guest = false }: { send: (e: ModelEvent) => void; /** The viewer is the Guest: "Sign in" is offered here. */ guest?: boolean } = $props();

  // Tools holds Settings; the other menus have no items yet, so they are shown but not offered.
  const BEFORE = ["file", "edit", "view"] as const;
  let toolsOpen = $state(false);
  let root: HTMLElement | undefined = $state();
  let tools: HTMLButtonElement | undefined = $state();

  function settings() {
    toolsOpen = false;
    // the item goes with the menu: focus rests on its trigger, where the dialog gives it back
    tools?.focus();
    send({ MenuAction: "Settings" });
  }

  function close(returnFocus: boolean) {
    toolsOpen = false;
    if (returnFocus) tools?.focus();
  }

  function toggleTools() {
    toolsOpen = !toolsOpen;
    // the menu takes the focus on its first item
    if (toolsOpen) void tick().then(() => items()[0]?.focus());
  }

  const items = () => [...(root?.querySelectorAll<HTMLElement>("[role=menuitem]") ?? [])];

  function onkeydown(e: KeyboardEvent) {
    if (toolsOpen && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      e.preventDefault();
      e.stopPropagation();
      const list = items();
      if (list.length === 0) return;
      const at = list.indexOf(document.activeElement as HTMLElement);
      const next = e.key === "ArrowDown" ? (at + 1) % list.length : (at <= 0 ? list.length - 1 : at - 1);
      list[next]!.focus();
      return;
    }
    if (e.key === "Escape" && toolsOpen) {
      // the menu's own: the model's Escape (clear the Query) is not for it
      e.preventDefault();
      e.stopPropagation();
      close(true);
    }
  }
</script>

<svelte:window onclick={(e) => toolsOpen && !root?.contains(e.target as Node) && close(false)} />

<!-- svelte-ignore a11y_no_noninteractive_element_interactions: Escape closes the open menu, as in any menu bar -->
<nav class="menu-bar" aria-label={t("ui-menu-bar")} bind:this={root} {onkeydown}>
  {#each BEFORE as id (id)}
    <div class="menu-wrap"><button type="button" class="menu-title" disabled>{t(`ui-menu-${id}`)}</button></div>
  {/each}
  <div class="menu-wrap">
    <button type="button" class="menu-title" bind:this={tools} aria-haspopup="menu" aria-expanded={toolsOpen} onclick={toggleTools}>{t("ui-menu-tools")}</button>
    {#if toolsOpen}
      <ul role="menu" class="menu menu-popup">
        <li role="none"><button type="button" role="menuitem" onclick={settings}>{t("ui-menu-settings")}</button></li>
      </ul>
    {/if}
  </div>
  <div class="menu-wrap"><button type="button" class="menu-title" disabled>{t("ui-menu-help")}</button></div>
  <span class="spacer"></span>
  {#if guest}<button type="button" onclick={() => send({ UserMenuItemChosen: { item: "SignIn", server: null } })}>{t("ui-SignIn")}</button>{/if}
  <button type="button" class="gear" aria-label={t("ui-settings")} title={`${t("ui-settings")} (Ctrl+,)`} onclick={() => send({ MenuAction: "Settings" })}>⚙</button>
</nav>
