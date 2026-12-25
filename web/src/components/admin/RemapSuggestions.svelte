<script lang="ts">
  import { untrack } from "svelte";
  import { m, t } from "../../lib/i18n.svelte";
  import SaveMark from "../SaveMark.svelte";
  import type { Message, ModelEvent, ServerFieldProblem, ServerRemapSuggestion } from "../../lib/types";

  let {
    server,
    database,
    saved,
    draft,
    error,
    problems,
    refusal,
    send,
  }: {
    server: string;
    database: string;
    /** The rules the Server has. */
    saved: ServerRemapSuggestion[];
    /** What the model holds of an unsaved edit: it counts it as pending. */
    draft: ServerRemapSuggestion[] | null;
    /** Why the edit was not saved. */
    error: Message | null;
    /** What the Server found wrong with it, each named by its rule. */
    problems: ServerFieldProblem[];
    /** Grows with every refusal. */
    refusal: number;
    send: (e: ModelEvent) => void;
  } = $props();

  const errorId = $props.id();
  const refused = $derived(error != null || problems.length > 0);

  // A row keeps its key while it is the same rule, so that a new list leaves the field being typed in alone.
  type Row = ServerRemapSuggestion & { key: number };
  let keys = 0;
  const same: ((a: ServerRemapSuggestion, b: ServerRemapSuggestion) => boolean)[] = [
    (a, b) => a.from === b.from && a.to === b.to,
    (a, b) => a.from !== "" && a.from === b.from,
    (a, b) => a.to !== "" && a.to === b.to,
  ];
  function keyed(list: ServerRemapSuggestion[], old: Row[]): Row[] {
    const left = [...old];
    const found: (Row | undefined)[] = list.map(() => undefined);
    for (const is of same) {
      list.forEach((rule, i) => {
        if (found[i]) return;
        const at = left.findIndex((row) => is(row, rule));
        if (at >= 0) found[i] = left.splice(at, 1)[0];
      });
    }
    return list.map((rule, i) => ({ from: rule.from, to: rule.to, key: found[i]?.key ?? keys++ }));
  }
  const unkeyed = () => rules.map(({ from, to }) => ({ from, to }));

  // The editor shows the model's draft (it has what others changed in the other rules), else the Server's rules.
  // Every view is a new object: only a different content replaces the fields.
  const content = () => JSON.stringify(draft ?? saved);
  let shown = untrack(content);
  let rules = $state<Row[]>(keyed(JSON.parse(shown), []));
  $effect(() => {
    const now = content();
    if (now === shown) return;
    shown = now;
    rules = keyed(JSON.parse(now), untrack(() => $state.snapshot(rules)));
  });

  // open when drawn again with unsaved text, and to show why a save was refused
  let details = $state<HTMLDetailsElement>();
  const startsOpen = untrack(() => draft != null);
  // each refusal, also the same reason again after the editor was closed by hand
  const refusals = $derived(refusal);
  $effect(() => {
    if (refusals > 0 && details) details.open = true;
  });

  /** Tells the model what the editor holds. */
  function report() {
    send({ ServerRemapSuggestionsEdited: { server, database, rules: unkeyed() } });
  }
</script>

<details open={startsOpen} bind:this={details}>
  <summary>{t("ui-admin-db-remap")}</summary>
  <small class="muted">{t("ui-admin-db-remap-help")}</small>
  <ul class="admin-list" aria-label={t("ui-admin-db-remap-of", { name: database })} aria-describedby={refused ? errorId : undefined}>
    {#each rules as rule, i (rule.key)}
      <li>
        <input aria-label={t("ui-settings-remap-from")} value={rule.from} oninput={(e) => { rule.from = e.currentTarget.value; report(); }} />
        <span aria-hidden="true">→</span>
        <input aria-label={t("ui-admin-db-remap-to")} value={rule.to} oninput={(e) => { rule.to = e.currentTarget.value; report(); }} />
        <button type="button" aria-label={t("ui-settings-remove")} onclick={() => { rules.splice(i, 1); report(); }}>×</button>
      </li>
    {/each}
  </ul>
  {#if refused}
    <div id={errorId} role="alert">
      {#if error}<p class="query-error">{m(error)}</p>{/if}
      {#each problems as problem, i (i)}<p class="query-error">{problem.field === "" ? problem.problem : `${problem.field}: ${problem.problem}`}</p>{/each}
    </div>
  {/if}
  <button type="button" onclick={() => { rules.push({ from: "", to: "", key: keys++ }); report(); }}>{t("ui-settings-remap-add")}</button>
  <button type="button" class="accent" onclick={() => send({ ServerRemapSuggestionsSet: { server, database, rules: unkeyed() } })}>{t("ui-admin-db-remap-save")}</button>
  <SaveMark parts={["server-remap", server, database]} />
</details>
