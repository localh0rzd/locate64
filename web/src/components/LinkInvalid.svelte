<script lang="ts">
  import { t } from "../lib/i18n.svelte";
</script>

<main class="card">
  <h1>{t("ui-link-invalid-title")}</h1>
  <p>{t("ui-link-invalid-body")}</p>
  <!-- the base href makes "./" the app root -->
  <a href="./">{t("ui-link-invalid-action")}</a>
</main>
