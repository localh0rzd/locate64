<script lang="ts">
  import { formatTime } from "../../lib/format";
  import { page, t } from "../../lib/i18n.svelte";
  import type { TunnelWatch } from "../../lib/tunnel.svelte";
  import type { AdminServerView } from "../../lib/types";

  /**
   * The Tunnel, read-only: what it is doing, and a warning when it is on without a Public URL. It follows the Server's
   * state alone; focus changes nothing in it, and it has nothing to focus. Lines come and go as the Server's state
   * changes (the part's height with them), never because focus moved.
   */
  let { view, tunnel }: { view: AdminServerView; tunnel: TunnelWatch | null } = $props();
  const server = $derived(view.server);
  const status = $derived(tunnel?.status ?? null);
  const pu = $derived(view.public_url);
  const on = $derived(status !== null && status.state !== "off");
  const noPublicUrl = $derived(on && pu.loaded && pu.url === "");
  const time = (secs: number) => formatTime(page.language, secs);
</script>

<section aria-labelledby={`tunnel-title-${server}`}>
  <h3 id={`tunnel-title-${server}`}>{t("ui-admin-tunnel")}</h3>
  <div class="tunnel-status" role="status">
    {#if status === null}
      <p class="muted">{tunnel?.unreadable ? t("ui-admin-tunnel-unreadable") : t("ui-loading")}</p>
    {:else if status.state === "off"}
      <p class="muted">{t("ui-admin-tunnel-off")}</p>
    {:else if status.state === "waiting_for_admin_password"}
      <p>{t("ui-admin-tunnel-waiting")}</p>
    {:else if status.state === "connecting"}
      <p>{t("ui-admin-tunnel-connecting")}</p>
    {:else if status.state === "connected"}
      <p>{t("ui-admin-tunnel-connected")}</p>
    {:else}
      <p class="query-error">{t("ui-admin-tunnel-failed", { error: status.error ?? "" })}</p>
      {#if status.retry_at !== null}<p class="muted">{t("ui-admin-tunnel-retry", { time: time(status.retry_at) })}</p>{/if}
    {/if}
    {#if on}
      <p class="muted">{status?.cloudflare_access ? t("ui-admin-tunnel-access-on") : t("ui-admin-tunnel-access-off")}</p>
    {/if}
    {#if noPublicUrl}<p class="query-error">{t("ui-admin-tunnel-no-public-url")}</p>{/if}
  </div>
</section>
