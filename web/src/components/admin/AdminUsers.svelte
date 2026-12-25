<script lang="ts">
  import { getContext, onMount } from "svelte";
  import { ADMIN_RESPONSES, type AdminResponses } from "../../lib/admin-responses";
  import { m, t } from "../../lib/i18n.svelte";
  import InlineConfirm from "../InlineConfirm.svelte";
  import SaveMark from "../SaveMark.svelte";
  import type { AdminServerView, ModelEvent } from "../../lib/types";

  let { view, send }: { view: AdminServerView; send: (e: ModelEvent) => void } = $props();
  const server = $derived(view.server);

  let name = $state("");
  let password = $state("");
  /** The User whose password-reset form is open, and what was typed. */
  let resetting = $state<string | null>(null);
  let resetPassword = $state("");

  function create(e: SubmitEvent) {
    e.preventDefault();
    send({ AdminUserCreateRequested: { server, name, password } });
  }

  function reset(e: SubmitEvent, user: string) {
    e.preventDefault();
    send({ AdminPasswordResetRequested: { server, name: user, password: resetPassword } });
  }

  function closeReset() {
    resetting = null;
    resetPassword = "";
  }

  // What the Server accepted empties its form (a created User, a password reset); a refused or failed call keeps what was typed.
  const responses = getContext<Pick<AdminResponses, "subscribe"> | undefined>(ADMIN_RESPONSES);
  onMount(() =>
    responses?.subscribe((r) => {
      if (!("Ok" in r.result) || r.server !== server || typeof r.call !== "object") return;
      if ("CreateUser" in r.call) {
        name = "";
        password = "";
      } else if ("ResetPassword" in r.call && r.call.ResetPassword.name === resetting) closeReset();
    }),
  );
</script>

<section aria-labelledby={`users-title-${server}`}>
  <h3 id={`users-title-${server}`}>{t("ui-admin-users")}</h3>
  {#if view.error}<p class="query-error" role="alert">{m(view.error)}</p>{/if}
  {#if view.loading}<p class="muted" role="status">{t("ui-loading")}</p>{/if}
  <ul class="admin-list">
    {#each view.users as user (user.name)}
      <li class="card-row">
        <div class="row-head">
          <strong>{user.name}</strong>
          {#if user.is_admin}<span class="pill">{t("ui-admin-user-admin")}</span>{/if}
          {#if user.disabled}<span class="pill">{t("ui-admin-user-disabled")}</span>{/if}
          <SaveMark parts={["user-disabled", server, user.name]} />
        </div>
        <div class="button-row">
        <button type="button" onclick={() => send({ AdminCredentialsRequested: { server, user: user.name } })}>{t("ui-admin-credentials-open")}</button>
        <button type="button" disabled={user.is_admin} onclick={() => send({ AdminSignInLinkRequested: { server, user: user.name } })}>{t("ui-admin-sign-in-link")}</button>
        <button type="button" disabled={!user.can_disable} onclick={() => send({ AdminUserDisabledSet: { server, name: user.name, disabled: !user.disabled } })}>
          {user.disabled ? t("ui-admin-user-enable") : t("ui-admin-user-disable")}
        </button>
        <button type="button" disabled={!user.can_reset_password} onclick={() => { resetting = user.name; resetPassword = ""; }}>{t("ui-admin-user-reset")}</button>
        <button type="button" disabled={!user.can_delete} onclick={() => send({ AdminUserDeleteRequested: { server, name: user.name } })}>{t("ui-admin-user-delete")}</button>
        </div>
        {#each [user.disabled_managed_reason, user.password_managed_reason, user.delete_managed_reason] as reason}
          {#if reason}<small class="muted">{m(reason)}</small>{/if}
        {/each}
        {#if view.pending_delete === user.name}
          <InlineConfirm label={t("ui-admin-user-delete")} confirmLabel={t("ui-admin-user-delete")} onconfirm={() => send({ AdminUserDeleteConfirmed: { server } })} oncancel={() => send({ AdminUserDeleteCancelled: { server } })}>
            {t("ui-admin-user-delete-confirm", { name: user.name })}
          </InlineConfirm>
        {/if}
        {#if resetting === user.name}
          <form class="inline-form" onsubmit={(e) => reset(e, user.name)}>
            <label>{t("ui-admin-new-password")} <input type="password" autocomplete="new-password" value={resetPassword} oninput={(e) => (resetPassword = e.currentTarget.value)} /></label>
            <button type="submit" class="accent">{t("ui-admin-user-reset")}</button>
            <button type="button" onclick={closeReset}>{t("ui-cancel")}</button>
          </form>
        {/if}
      </li>
    {/each}
  </ul>
  <form class="inline-form" onsubmit={create}>
    <label>{t("ui-admin-new-user")} <input value={name} oninput={(e) => (name = e.currentTarget.value)} /></label>
    <label>{t("ui-admin-password")} <input type="password" autocomplete="new-password" value={password} oninput={(e) => (password = e.currentTarget.value)} /></label>
    <button type="submit" class="accent">{t("ui-admin-user-add")}</button>
  </form>
  <button type="button" class="start" onclick={() => send({ AdminUsersRequested: { server } })}>{t("ui-settings-tokens-reload")}</button>
</section>
