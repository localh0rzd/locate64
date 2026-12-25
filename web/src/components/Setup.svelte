<script lang="ts">
  import { t } from "../lib/i18n.svelte";

  let {
    onsubmit,
    onsignin,
    failure,
    notice = null,
  }: {
    /** Resolves when the attempt is over. */
    onsubmit: (token: string, password: string) => Promise<void>;
    onsignin: () => void;
    failure: "token" | "other" | null;
    /** Something the page has to say after signing out (for example that the local data could not be deleted). */
    notice?: string | null;
  } = $props();
  let token = $state("");
  let password = $state("");
  let again = $state("");
  let mismatch = $state(false);
  let busy = $state(false);

  async function submit() {
    if (busy) return;
    mismatch = password !== again;
    if (mismatch) return;
    busy = true;
    try {
      await onsubmit(token.trim(), password);
    } finally {
      busy = false;
    }
  }
</script>

<main class="card">
  <h1>{t("ui-setup-title")}</h1>
  {#if notice}<p class="notice" role="status">{notice}</p>{/if}
  <p>{t("ui-setup-hint")}</p>
  <form
    onsubmit={(e) => {
      e.preventDefault();
      void submit();
    }}
  >
    <label>{t("ui-username")} <input name="username" value="admin" autocomplete="username" readonly /></label>
    <label>{t("ui-setup-token")} <input name="token" autocomplete="off" bind:value={token} required /></label>
    <label>{t("ui-password")} <input name="password" type="password" autocomplete="new-password" bind:value={password} required /></label>
    <label>{t("ui-password-repeat")} <input name="password-repeat" type="password" autocomplete="new-password" bind:value={again} required /></label>
    {#if mismatch}
      <p class="query-error" role="alert">{t("ui-setup-mismatch")}</p>
    {:else if failure}
      <p class="query-error" role="alert">{failure === "token" ? t("ui-setup-token-refused") : t("ui-setup-failed")}</p>
    {/if}
    <!-- the room is always there, so the waiting text moves nothing -->
    <p class="muted setup-status" role="status">{busy ? t("ui-setup-waiting") : ""}</p>
    <button type="submit" class="accent" disabled={busy}>{t("ui-setup-submit")}</button>
  </form>
  <button type="button" disabled={busy} onclick={() => !busy && onsignin()}>{t("ui-setup-sign-in-instead")}</button>
</main>
