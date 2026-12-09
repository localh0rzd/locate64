<script lang="ts">
  import { tick } from "svelte";
  import { clamp } from "../lib/clamp";
  import { t } from "../lib/i18n.svelte";
  import type { ModelEvent, ViewMode } from "../lib/types";

  let {
    send,
    guest = false,
    admin = false,
    viewModes = [],
    viewMode = null,
  }: {
    send: (e: ModelEvent) => void;
    /** The viewer is the Guest: "Sign in" is offered here. */
    guest?: boolean;
    /** The viewer is the Admin: Tools has "Add a folder…". */
    admin?: boolean;
    /** The view modes the window offers; View lists them, which stay there when the toolbar is too narrow for its segments. */
    viewModes?: ViewMode[];
    viewMode?: ViewMode | null;
  } = $props();

  // File, Edit and Help have no items yet, so they are shown but not offered.
  type Menu = "view" | "tools";
  let open = $state<Menu | null>(null);
  let root: HTMLElement | undefined = $state();
  const triggers: Partial<Record<Menu, HTMLButtonElement>> = $state({});

  function choose(event: ModelEvent) {
    const menu = open;
    open = null;
    // the item goes with the menu: focus rests on its trigger, where the dialog gives it back
    if (menu) triggers[menu]?.focus();
    send(event);
  }

  function close(returnFocus: boolean) {
    const menu = open;
    open = null;
    if (returnFocus && menu) triggers[menu]?.focus();
  }

  function toggle(menu: Menu) {
    open = open === menu ? null : menu;
    // the menu takes the focus on its first item
    if (open) void tick().then(() => items()[0]?.focus());
  }

  const items = () => [...(root?.querySelectorAll<HTMLElement>("[role^=menuitem]") ?? [])];

  function onkeydown(e: KeyboardEvent) {
    if (open && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      e.preventDefault();
      e.stopPropagation();
      const list = items();
      if (list.length === 0) return;
      const at = list.indexOf(document.activeElement as HTMLElement);
      const next = e.key === "ArrowDown" ? (at + 1) % list.length : (at <= 0 ? list.length - 1 : at - 1);
      list[next]!.focus();
      return;
    }
    if (e.key === "Escape" && open) {
      // the menu's own: the model's Escape (clear the Query) is not for it
      e.preventDefault();
      e.stopPropagation();
      close(true);
    }
  }
</script>

<svelte:window onclick={(e) => open && !root?.contains(e.target as Node) && close(false)} />

<!-- svelte-ignore a11y_no_noninteractive_element_interactions: Escape closes the open menu, as in any menu bar -->
<nav class="menu-bar" aria-label={t("ui-menu-bar")} bind:this={root} {onkeydown}>
  {#each ["file", "edit"] as id (id)}
    <div class="menu-wrap"><button type="button" class="menu-title" disabled>{t(`ui-menu-${id}`)}</button></div>
  {/each}
  <div class="menu-wrap">
    <button type="button" class="menu-title" bind:this={triggers.view} aria-haspopup="menu" aria-expanded={open === "view"} onclick={() => toggle("view")}>{t("ui-menu-view")}</button>
    {#if open === "view"}
      <ul role="menu" class="menu menu-popup" use:clamp>
        {#each viewModes as mode (mode)}
          <li role="none">
            <button type="button" role="menuitemradio" aria-checked={viewMode === mode} onclick={() => choose({ ViewSwitched: mode })}>{t(`ui-${mode}`)}</button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
  <div class="menu-wrap">
    <button type="button" class="menu-title" bind:this={triggers.tools} aria-haspopup="menu" aria-expanded={open === "tools"} onclick={() => toggle("tools")}>{t("ui-menu-tools")}</button>
    {#if open === "tools"}
      <ul role="menu" class="menu menu-popup" use:clamp>
        <li role="none"><button type="button" role="menuitem" onclick={() => choose({ MenuAction: "Settings" })}>{t("ui-menu-settings")}</button></li>
        {#if admin}
          <li role="none"><button type="button" role="menuitem" onclick={() => choose({ MenuAction: "AddFolder" })}>{t("ui-menu-add-folder")}</button></li>
        {/if}
      </ul>
    {/if}
  </div>
  <div class="menu-wrap"><button type="button" class="menu-title" disabled>{t("ui-menu-help")}</button></div>
  <span class="spacer"></span>
  {#if guest}<button type="button" onclick={() => send({ UserMenuItemChosen: { item: "SignIn", server: null } })}>{t("ui-SignIn")}</button>{/if}
  <button type="button" class="gear" aria-label={t("ui-settings")} title={`${t("ui-settings")} (Ctrl+,)`} onclick={() => send({ MenuAction: "Settings" })}>⚙</button>
</nav>
