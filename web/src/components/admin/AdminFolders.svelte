<script lang="ts">
  import type { AdminView, ModelEvent, TransformPresetChoice } from "../../lib/types";
  import AdminDatabases from "./AdminDatabases.svelte";

  /** The Indexed folders category: a Server's Databases and Global exclusions. */
  let { admin, send, transformPresets }: { admin: AdminView; send: (e: ModelEvent) => void; transformPresets: TransformPresetChoice[] } = $props();
</script>

<div id="admin-folders" class="admin-folders">
  {#each admin.servers as server (server.server)}
    <div class="admin-server">
      <AdminDatabases view={server} {send} {transformPresets} />
    </div>
  {/each}
</div>
