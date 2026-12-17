<script lang="ts">
  import { formatDate } from "../../lib/format";
  import { m, page, t } from "../../lib/i18n.svelte";
  import type { AdminServerView, ModelEvent } from "../../lib/types";

  let { view, send }: { view: AdminServerView; send: (e: ModelEvent) => void } = $props();
  const server = $derived(view.server);
  const credentials = $derived(view.credentials);
</script>

{#if credentials.error && !credentials.user}<p class="query-error" role="alert">{m(credentials.error)}</p>{/if}
{#if credentials.user}
  {@const user = credentials.user}
  <section aria-labelledby={`credentials-title-${server}`}>
    <h3 id={`credentials-title-${server}`}>{t("ui-admin-credentials-of", { name: user })}</h3>
    {#if credentials.error}<p class="query-error" role="alert">{m(credentials.error)}</p>{/if}
    {#if credentials.loading}<p class="muted" role="status">{t("ui-loading")}</p>{/if}
    <h4>{t("ui-ApiTokens")}</h4>
    <ul class="admin-list actions-end" aria-label={t("ui-ApiTokens")}>
      {#each credentials.tokens as token (token.id)}
        <li>
          <strong>{token.name}</strong>
          <small>{formatDate(page.language, token.created)}</small>
          <button type="button" onclick={() => send({ AdminTokenRevoked: { server, user, id: token.id } })}>{t("ui-settings-token-revoke")}</button>
        </li>
      {:else}
        {#if !credentials.loading}<li class="muted">{t("ui-settings-tokens-none")}</li>{/if}
      {/each}
    </ul>
    <h4>{t("ui-admin-sessions")}</h4>
    <ul class="admin-list actions-end" aria-label={t("ui-admin-sessions")}>
      {#each credentials.sessions as session (session.id)}
        <li>
          <span>{t("ui-admin-session-until", { when: formatDate(page.language, session.expires) })}</span>
          <button type="button" onclick={() => send({ AdminSessionEnded: { server, user, id: session.id } })}>{t("ui-admin-session-end")}</button>
        </li>
      {:else}
        {#if !credentials.loading}<li class="muted">{t("ui-admin-sessions-none")}</li>{/if}
      {/each}
    </ul>
  </section>
{/if}
