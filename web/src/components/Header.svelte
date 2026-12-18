<script lang="ts">
  import { clamp } from "../lib/clamp";
  import { menuKeys } from "../lib/menu-keys";
  import { t } from "../lib/i18n.svelte";
  import type { Header, ModelEvent } from "../lib/types";

  let {
    header,
    send,
    onanother = null,
  }: {
    header: Header;
    send: (e: ModelEvent) => void;
    /** Signed in by Cloudflare Access: "Sign in as another user" is offered, and opens the sign-in page. */
    onanother?: (() => void) | null;
  } = $props();
  let open = $state(false);
  const named = $derived(header.user ? t("ui-user-menu-named", { name: header.user }) : undefined);
</script>

<header class="app-header">
  <strong class="server-name">{header.server_name ?? "locate64"}</strong>
  {#if header.guest}
    <span class="guest-badge">{t("ui-guest")}</span>
  {/if}
  <span class="spacer"></span>
  <label class="language">
    <span class="sr-only">{t("ui-language")}</span>
    <select
      aria-label={t("ui-language")}
      onchange={(e) => send({ LanguageChosen: e.currentTarget.value })}
    >
      {#each header.languages as choice (choice.language)}
        <option value={choice.language} selected={choice.selected}>{choice.language.toUpperCase()}</option>
      {/each}
    </select>
    <span class="caret" aria-hidden="true">▾</span>
  </label>
  <div class="user-menu">
    <button
      type="button"
      aria-haspopup="menu"
      aria-expanded={open}
      aria-label={named}
      title={named}
      onclick={() => (open = !open)}
    >
      <span class="user-name">{header.user ?? t("ui-user-menu")}</span>
      <span aria-hidden="true">▾</span>
    </button>
    {#if open}
      <ul role="menu" class="menu" use:clamp use:menuKeys={() => (open = false)}>
        {#each header.user_menu as item (item)}
          {#if item === "SignOut" && onanother}
          <li role="none">
            <button
              type="button"
              role="menuitem"
              onclick={() => {
                open = false;
                onanother();
              }}>{t("ui-sign-in-as-another")}</button
            >
          </li>
          {/if}
          <li role="none">
            <button
              type="button"
              role="menuitem"
              onclick={() => {
                open = false;
                send({ UserMenuItemChosen: { item, server: null } });
              }}>{t(`ui-${item}`)}</button
            >
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</header>
