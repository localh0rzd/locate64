<script lang="ts">
  import { t } from "../../lib/i18n.svelte";
  import type { AdminView, ModelEvent, TransformPresetChoice } from "../../lib/types";
  import AdminDatabases from "./AdminDatabases.svelte";

  /** The Indexed folders category: a Server's Databases and Global exclusions. */
  let { admin, send, transformPresets }: { admin: AdminView; send: (e: ModelEvent) => void; transformPresets: TransformPresetChoice[] } = $props();
</script>

<div id="admin-folders" class="admin-folders">
  {#each admin.servers as server (server.server)}
    <div class="admin-server">
      <button type="button" class="add-folder" onclick={() => send({ FolderWizardOpened: { server: server.server, edit: null } })}>{t("ui-menu-add-folder")}</button>
      <AdminDatabases view={server} {send} {transformPresets} />
    </div>
  {/each}
</div>
