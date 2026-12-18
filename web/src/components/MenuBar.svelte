<script lang="ts">
  import { clamp } from "../lib/clamp";
  import { menuKeys } from "../lib/menu-keys";
  import { t } from "../lib/i18n.svelte";
  import { columnSteps, phoneColumns, resultsBox, sizeForColumns } from "../lib/tile-fit.svelte";
  import type { ModelEvent, ViewMode } from "../lib/types";

  let {
    send,
    guest = false,
    admin = false,
    viewModes = [],
    viewMode = null,
    phoneThumbnailSize = null,
  }: {
    send: (e: ModelEvent) => void;
    /** The viewer is the Guest: "Sign in" is offered here. */
    guest?: boolean;
    /** The viewer is the Admin: Tools has "Add a folder…". */
    admin?: boolean;
    /** The view modes the window offers; View lists them, which stay there when the toolbar is too narrow for its segments. */
    viewModes?: ViewMode[];
    viewMode?: ViewMode | null;
    /** On a phone in Thumbnails view, the kept thumbnail size: View has the slider the toolbar has no room for. */
    phoneThumbnailSize?: number | null;
  } = $props();

  // The slider has one position per column count the phone's results offer, the largest tiles at its right end.
  // Until Results has measured itself, the window's width stands in for its own (a phone's results are as wide).
  let windowWidth = $state(375);
  const width = $derived(resultsBox.width || windowWidth);
  const height = $derived(resultsBox.height || Infinity);
  const steps = $derived(columnSteps(width, height));
  const position = $derived(phoneThumbnailSize === null ? 0 : Math.max(0, steps.length - 1 - steps.indexOf(phoneColumns(width, height, phoneThumbnailSize))));
  function slid(value: number) {
    const perRow = steps[steps.length - 1 - value];
    if (perRow === undefined || value === position) return;
    send({ ThumbnailSizeChanged: sizeForColumns(width, perRow) });
  }

  type Menu = "view" | "tools";
  let open = $state<Menu | null>(null);
  const triggers: Partial<Record<Menu, HTMLButtonElement>> = $state({});

  function choose(event: ModelEvent) {
    const menu = open;
    open = null;
    // the item goes with the menu: focus rests on its trigger, where the dialog gives it back
    if (menu) triggers[menu]?.focus();
    send(event);
  }

  const close = () => (open = null);
  const toggle = (menu: Menu) => (open = open === menu ? null : menu);
</script>

<svelte:window bind:innerWidth={windowWidth} />

<nav class="menu-bar" aria-label={t("ui-menu-bar")}>
  <div class="menu-wrap">
    <button type="button" class="menu-title" bind:this={triggers.view} aria-haspopup="menu" aria-expanded={open === "view"} onclick={() => toggle("view")}>{t("ui-menu-view")}</button>
    {#if open === "view"}
      <ul role="menu" class="menu menu-popup" use:clamp use:menuKeys={close}>
        {#each viewModes as mode (mode)}
          <li role="none">
            <button type="button" role="menuitemradio" aria-checked={viewMode === mode} onclick={() => choose({ ViewSwitched: mode })}>{t(`ui-${mode}`)}</button>
          </li>
        {/each}
        {#if phoneThumbnailSize !== null}
          <li role="none" class="separator"></li>
          <li role="none">
            <label class="menu-slider">
              {t("ui-thumbnail-size")}
              <input type="range" min="0" max={steps.length - 1} step="1" value={position} oninput={(e) => slid(Number(e.currentTarget.value))} />
            </label>
          </li>
        {/if}
      </ul>
    {/if}
  </div>
  <div class="menu-wrap">
    <button type="button" class="menu-title" bind:this={triggers.tools} aria-haspopup="menu" aria-expanded={open === "tools"} onclick={() => toggle("tools")}>{t("ui-menu-tools")}</button>
    {#if open === "tools"}
      <ul role="menu" class="menu menu-popup" use:clamp use:menuKeys={close}>
        <li role="none"><button type="button" role="menuitem" onclick={() => choose({ MenuAction: "Settings" })}>{t("ui-menu-settings")}</button></li>
        {#if admin}
          <li role="none"><button type="button" role="menuitem" onclick={() => choose({ MenuAction: "AddFolder" })}>{t("ui-menu-add-folder")}</button></li>
        {/if}
      </ul>
    {/if}
  </div>
  <span class="spacer"></span>
  {#if guest}<button type="button" onclick={() => send({ UserMenuItemChosen: { item: "SignIn", server: null } })}>{t("ui-SignIn")}</button>{/if}
</nav>
