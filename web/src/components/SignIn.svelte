<script lang="ts">
  import { t } from "../lib/i18n.svelte";

  let { onsubmit, failure }: { onsubmit: (username: string, password: string) => void; failure: { retryAfter: number | null } | null } = $props();
  let username = $state("");
  let password = $state("");
</script>

<main class="card">
  <h1>locate64</h1>
  <form
    onsubmit={(e) => {
      e.preventDefault();
      onsubmit(username, password);
    }}
  >
    <label>{t("ui-username")} <input name="username" autocomplete="username" bind:value={username} required /></label>
    <label>{t("ui-password")} <input name="password" type="password" autocomplete="current-password" bind:value={password} required /></label>
    {#if failure}<p class="query-error" role="alert">{failure.retryAfter === null ? t("ui-sign-in-failed") : t("ui-sign-in-rate-limited", { seconds: failure.retryAfter })}</p>{/if}
    <button type="submit">{t("ui-sign-in")}</button>
  </form>
</main>
