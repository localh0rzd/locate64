<script lang="ts">
  import { t } from "../lib/i18n.svelte";
  import { toast } from "../lib/toast.svelte";
</script>

{#if toast.ok !== null}
  <p class="toast" role="status">{toast.ok ? t("ui-copied") : t("ui-copy-failed")}</p>
{/if}
