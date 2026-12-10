<script lang="ts">
  import { t } from "../../lib/i18n.svelte";
  import type { AdminView, ModelEvent } from "../../lib/types";
  import AdminGuestAccess from "./AdminGuestAccess.svelte";
  import AdminPublicUrl from "./AdminPublicUrl.svelte";
  import AdminAccess from "./AdminAccess.svelte";
  import AdminCredentials from "./AdminCredentials.svelte";
  import AdminUpdateHistory from "./AdminUpdateHistory.svelte";
  import AdminUsers from "./AdminUsers.svelte";
  import SignInLinkDialog from "./SignInLinkDialog.svelte";

  /** The Server category: Users, their tokens, Guest access, Access rules and the Update history. */
  let { admin, send }: { admin: AdminView; send: (e: ModelEvent) => void } = $props();
</script>

<section id="admin" aria-labelledby="admin-title">
  <h2 id="admin-title">{t("ui-admin")}</h2>
  {#each admin.servers as server (server.server)}
    <div class="admin-server">
      <AdminUsers view={server} {send} />
      <AdminCredentials view={server} {send} />
      <AdminGuestAccess view={server} {send} />
      <AdminPublicUrl view={server} {send} />
      <AdminAccess view={server} {send} />
      <AdminUpdateHistory view={server} {send} />
      {#if server.credentials.sign_in_link}
        {@const link = server.credentials.sign_in_link}
        <SignInLinkDialog user={link.user} url={link.url} expires={link.expires} ondismiss={() => send({ AdminSignInLinkDismissed: { server: server.server } })} />
      {/if}
    </div>
  {/each}
</section>
