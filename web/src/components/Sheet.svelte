<script lang="ts">
  import type { Snippet } from "svelte";
  import { t } from "../lib/i18n.svelte";

  // A panel that covers the lower part of the results on a phone. The model
  // says which sheet is open (`ViewState.sheet`) and gives it the focus;
  // closing is its event (`SheetClosed`), which is idempotent, so a tap on the
  // backdrop and on the button together cannot close anything else.
  let { label, onclose, children }: { label: string; onclose: () => void; children: Snippet } = $props();

  let element: HTMLElement | undefined = $state();
  const titleId = $props.id();

  export function focus() {
    element?.focus();
  }
  export function owns(el: Element | null): boolean {
    return el !== null && !!element?.contains(el);
  }

  // Tab stays inside the sheet while it is open.
  function trap(e: KeyboardEvent) {
    if (e.key !== "Tab" || !element) return;
    const items = [...element.querySelectorAll<HTMLElement>("button, input, select, a[href], [tabindex]:not([tabindex='-1'])")].filter((el) => !el.hasAttribute("disabled"));
    if (items.length === 0) {
      e.preventDefault();
      return;
    }
    const first = items[0]!;
    const last = items[items.length - 1]!;
    const active = document.activeElement;
    if (e.shiftKey && (active === first || active === element)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && active === last) {
      e.preventDefault();
      first.focus();
    }
  }
</script>

<div class="sheet-backdrop" role="presentation" onclick={onclose}></div>
<div class="sheet" role="dialog" aria-modal="true" aria-labelledby={titleId} tabindex="-1" bind:this={element} onkeydown={trap}>
  <div class="sheet-bar">
    <strong id={titleId}>{label}</strong>
    <button type="button" aria-label={t("ui-close")} onclick={onclose}>×</button>
  </div>
  <div class="sheet-body">{@render children()}</div>
</div>
