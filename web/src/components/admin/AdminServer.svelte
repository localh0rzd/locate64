<script lang="ts">
  import { t } from "../../lib/i18n.svelte";
  import type { TunnelWatch } from "../../lib/tunnel.svelte";
  import type { AdminView, ModelEvent } from "../../lib/types";
  import AdminGuestAccess from "./AdminGuestAccess.svelte";
  import AdminPublicUrl from "./AdminPublicUrl.svelte";
  import AdminTunnel from "./AdminTunnel.svelte";
  import AdminAccess from "./AdminAccess.svelte";
  import AdminCredentials from "./AdminCredentials.svelte";
  import AdminUpdateHistory from "./AdminUpdateHistory.svelte";
  import AdminUsers from "./AdminUsers.svelte";
  import SignInLinkDialog from "./SignInLinkDialog.svelte";

  /** The Server category: Users, their tokens, Guest access, the Public URL, the Tunnel, Access rules and the Update history. */
  let { admin, send, tunnel = null }: { admin: AdminView; send: (e: ModelEvent) => void; tunnel?: TunnelWatch | null } = $props();
</script>

<section id="admin" aria-labelledby="admin-title">
  <h2 id="admin-title">{t("ui-admin")}</h2>
  {#each admin.servers as server (server.server)}
    <div class="admin-server">
      <AdminUsers view={server} {send} />
      <AdminCredentials view={server} {send} />
      <AdminGuestAccess view={server} {send} />
      <AdminPublicUrl view={server} {send} />
      <AdminTunnel view={server} {tunnel} />
      <AdminAccess view={server} {send} />
      <AdminUpdateHistory view={server} {send} />
      {#if server.credentials.sign_in_link}
        {@const link = server.credentials.sign_in_link}
        <SignInLinkDialog user={link.user} url={link.url} expires={link.expires} ondismiss={() => send({ AdminSignInLinkDismissed: { server: server.server } })} />
      {/if}
    </div>
  {/each}
</section>
