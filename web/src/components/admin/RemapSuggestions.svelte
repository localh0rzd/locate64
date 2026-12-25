<script lang="ts">
  import { t } from "../../lib/i18n.svelte";
  import SaveMark from "../SaveMark.svelte";
  import type { ModelEvent, ServerFieldProblem, ServerRemapSuggestion } from "../../lib/types";

  let {
    server,
    database,
    saved,
    send,
  }: {
    server: string;
    database: string;
    /** The rules the Server has. */
    saved: ServerRemapSuggestion[];
    send: (e: ModelEvent) => void;
  } = $props();

  let rules = $state<ServerRemapSuggestion[]>([]);
  let shown = "";
  // What the Server has replaces what was edited only when it differs from what was last shown (every view is a new object).
  $effect(() => {
    const now = JSON.stringify(saved);
    if (now === shown) return;
    shown = now;
    rules = saved.map((r) => ({ ...r }));
  });
</script>

<details>
  <summary>{t("ui-admin-db-remap")}</summary>
  <small class="muted">{t("ui-admin-db-remap-help")}</small>
  <ul class="admin-list" aria-label={t("ui-admin-db-remap-of", { name: database })}>
    {#each rules as rule, i (i)}
      <li>
        <input aria-label={t("ui-settings-remap-from")} value={rule.from} oninput={(e) => (rule.from = e.currentTarget.value)} />
        <span aria-hidden="true">→</span>
        <input aria-label={t("ui-admin-db-remap-to")} value={rule.to} oninput={(e) => (rule.to = e.currentTarget.value)} />
        <button type="button" aria-label={t("ui-settings-remove")} onclick={() => rules.splice(i, 1)}>×</button>
      </li>
    {/each}
  </ul>
  <button type="button" onclick={() => rules.push({ from: "", to: "" })}>{t("ui-settings-remap-add")}</button>
  <button type="button" class="accent" onclick={() => send({ ServerRemapSuggestionsSet: { server, database, rules: $state.snapshot(rules) } })}>{t("ui-admin-db-remap-save")}</button>
  <SaveMark parts={["server-remap", server, database]} />
</details>
