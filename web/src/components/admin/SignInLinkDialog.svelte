<script lang="ts">
  import { tick } from "svelte";
  import { formatDate } from "../../lib/format";
  import { page, t } from "../../lib/i18n.svelte";

  let {
    user,
    url,
    expires,
    ondismiss,
  }: { user: string; url: string; expires: number; ondismiss: () => void } = $props();

  let dialog: HTMLElement | undefined = $state();
  let copied = $state<"yes" | "no" | null>(null);

  $effect(() => {
    // the dialog opens with the focus on Close, and the page behind it does not take keys
    void tick().then(() => dialog?.querySelector<HTMLElement>("[data-close]")?.focus());
  });

  async function copy() {
    try {
      await navigator.clipboard.writeText(url);
      copied = "yes";
    } catch {
      copied = "no";
    }
  }

  /** Keeps Tab inside the dialog; Escape closes it. */
  function keydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      ondismiss();
    } else if (e.key === "Tab" && dialog) {
      const items = [...dialog.querySelectorAll<HTMLElement>("button, input")];
      const first = items[0];
      const last = items[items.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last?.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first?.focus();
      }
    }
  }
</script>

<div class="modal-backdrop">
  <div bind:this={dialog} class="modal" role="dialog" aria-modal="true" aria-labelledby="sign-in-link-title" tabindex="-1" onkeydown={keydown}>
    <h3 id="sign-in-link-title">{t("ui-admin-link-title", { name: user })}</h3>
    <label>
      {t("ui-admin-link-url")}
      <input readonly value={url} onfocus={(e) => e.currentTarget.select()} />
    </label>
    <p class="muted">{t("ui-admin-link-expiry", { when: formatDate(page.language, expires) })}</p>
    <div class="modal-buttons">
      <button type="button" onclick={copy}>{t("ui-admin-link-copy")}</button>
      <button type="button" data-close onclick={ondismiss}>{t("ui-admin-link-close")}</button>
    </div>
    {#if copied}<p role="status" class="muted">{copied === "yes" ? t("ui-admin-link-copied") : t("ui-admin-link-copy-failed")}</p>{/if}
  </div>
</div>
