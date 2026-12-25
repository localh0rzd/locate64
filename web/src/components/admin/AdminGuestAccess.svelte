<script lang="ts">
  import { m, t } from "../../lib/i18n.svelte";
  import SaveMark from "../SaveMark.svelte";
  import type { AdminServerView, ModelEvent } from "../../lib/types";

  let { view, send }: { view: AdminServerView; send: (e: ModelEvent) => void } = $props();
  const server = $derived(view.server);
  const guest = $derived(view.guest_access);
</script>

<section aria-labelledby={`guest-access-title-${server}`}>
  <h3 id={`guest-access-title-${server}`}>{t("ui-admin-guest-access")}</h3>
  <div class="marked">
  <label class="check">
    <input
      type="checkbox"
      checked={guest.enabled}
      disabled={guest.locked || guest.loading || !guest.loaded}
      onchange={(e) => {
        // the model decides what a flip means; the box shows what the model holds
        send({ AdminGuestAccessSet: { server, enabled: e.currentTarget.checked } });
        e.currentTarget.checked = guest.enabled;
      }}
    />
    {t("ui-admin-guest-access")}
  </label>
  <SaveMark parts={["guest-access", server]} />
  </div>
  {#if guest.locked_reason}<p class="muted">{m(guest.locked_reason)}</p>{/if}
  {#if guest.hint}<p class="muted" role="status">{m(guest.hint)}</p>{/if}
  {#if guest.error}<p class="query-error" role="alert">{m(guest.error)}</p>{/if}
</section>
