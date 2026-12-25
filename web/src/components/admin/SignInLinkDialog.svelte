<script lang="ts">
  import { isInert, trapTab } from "../../lib/dialog";
  import { tick } from "svelte";
  import { copyText } from "../../lib/clipboard";
  import { formatDate } from "../../lib/format";
  import { page, t } from "../../lib/i18n.svelte";
  import { showCopyToast } from "../../lib/toast.svelte";

  let {
    user,
    url,
    expires,
    ondismiss,
  }: { user: string; url: string; expires: number; ondismiss: () => void } = $props();

  let dialog: HTMLElement | undefined = $state();

  $effect(() => {
    // the dialog opens with the focus on Close, and the page behind it does not take keys
    void tick().then(() => dialog?.querySelector<HTMLElement>("[data-close]")?.focus());
  });

  async function copy() {
    showCopyToast(await copyText(url));
  }

  // Keeps Tab inside the dialog; Escape closes it. Caught on the way down, also with the focus on the page: the
  // Settings dialog under this one listens on the window too, and must not see these keys.
  function keydown(e: KeyboardEvent) {
    // behind the close question they are the question's
    if (dialog && isInert(dialog)) return;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      ondismiss();
    } else if (e.key === "Tab" && dialog) {
      e.stopPropagation();
      trapTab(e, dialog);
    }
  }
</script>

<svelte:window onkeydowncapture={keydown} />

<div class="modal-backdrop">
  <div bind:this={dialog} class="modal" role="dialog" aria-modal="true" aria-labelledby="sign-in-link-title" tabindex="-1">
    <h3 id="sign-in-link-title">{t("ui-admin-link-title", { name: user })}</h3>
    <label>
      {t("ui-admin-link-url")}
      <input readonly value={url} onfocus={(e) => e.currentTarget.select()} />
    </label>
    <p class="muted">{t("ui-admin-link-expiry", { when: formatDate(page.language, expires) })}</p>
    <div class="modal-buttons">
      <button type="button" class="accent" onclick={copy}>{t("ui-admin-link-copy")}</button>
      <button type="button" data-close onclick={ondismiss}>{t("ui-admin-link-close")}</button>
    </div>
  </div>
</div>
