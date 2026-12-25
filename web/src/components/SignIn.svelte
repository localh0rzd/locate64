<script lang="ts">
  import { t } from "../lib/i18n.svelte";
  import { ssoMessageId } from "../lib/oidc-sign-in";

  let {
    onsubmit,
    failure,
    notice = null,
    onsetup = null,
    onback = null,
    sso = null,
  }: {
    onsubmit: (username: string, password: string) => void;
    failure: { retryAfter: number | null } | null;
    /** Something the page has to say after signing out (for example that the local data could not be deleted). */
    notice?: string | null;
    /** Setup is still required: the way back to the setup page. */
    onsetup?: (() => void) | null;
    /** Someone is signed in already (by Cloudflare Access) and asked for another User: the way back without signing in. */
    onback?: (() => void) | null;
    /** OIDC is on and the page does not leave for the provider by itself: one "Sign in" button, and why the last sign-in failed (a code of the Server's callback). */
    sso?: { error: string | null; start: () => void } | null;
  } = $props();

  let username = $state("");
  let password = $state("");
</script>

<main class="card">
  <h1>locate64</h1>
  {#if notice}<p class="notice" role="status">{notice}</p>{/if}
  {#if sso}
    {#if sso.error}<p class="query-error" role="alert">{t(ssoMessageId(sso.error))}</p>{/if}
    <button type="button" class="accent" onclick={sso.start}>{t("ui-sign-in")}</button>
  {:else}
  <form
    onsubmit={(e) => {
      e.preventDefault();
      onsubmit(username, password);
    }}
  >
    <label>{t("ui-username")} <input name="username" autocomplete="username" bind:value={username} required /></label>
    <label>{t("ui-password")} <input name="password" type="password" autocomplete="current-password" bind:value={password} required /></label>
    {#if failure}<p class="query-error" role="alert">{failure.retryAfter === null ? t("ui-sign-in-failed") : t("ui-sign-in-rate-limited", { seconds: failure.retryAfter })}</p>{/if}
    <button type="submit" class="accent">{t("ui-sign-in")}</button>
  </form>
  {/if}
  {#if onback}<button type="button" onclick={onback}>{t("ui-sign-in-back")}</button>{/if}
  {#if onsetup}<button type="button" onclick={onsetup}>{t("ui-setup-back")}</button>{/if}
</main>
