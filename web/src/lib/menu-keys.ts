import { tick } from "svelte";

const ITEMS = "[role^=menuitem]:not(:disabled), input:not(:disabled)";

/**
 * Svelte action for every popup with `role="menu"`: while the menu is open its keys are its own, and the page (the
 * model's hit list and Query) does not see them. The menu takes the focus on its first item; the up and down arrows,
 * Home and End move between the items. Escape closes it and gives the focus back to the button that opened it; Tab
 * closes it too and goes on from that button. A press outside the menu closes it.
 *
 * The opening button is the expanded `aria-haspopup="menu"` one beside the menu; a context menu has none.
 */
export function menuKeys(node: HTMLElement, close: () => void) {
  const trigger = () =>
    node.parentElement?.querySelector<HTMLElement>('[aria-haspopup="menu"][aria-expanded="true"]') ?? null;

  function dismiss() {
    const button = trigger(); // before it is no longer expanded
    close();
    button?.focus();
  }

  function keydown(e: KeyboardEvent) {
    const target = e.target as Node;
    // the focus is on the page itself after a press on the menu's padding; a dialog opened meanwhile keeps its keys
    if (!node.contains(target) && !trigger()?.contains(target) && target !== document.body) return;
    if (e.key === "Tab") return dismiss();
    e.stopPropagation();
    const slider = target instanceof HTMLInputElement && target.type === "range";
    const items = [...node.querySelectorAll<HTMLElement>(ITEMS)];
    const at = items.indexOf(document.activeElement as HTMLElement);
    let next: number | null = null;
    switch (e.key) {
      case "Escape":
        e.preventDefault();
        return dismiss();
      case "ArrowDown":
        next = (at + 1) % items.length;
        break;
      case "ArrowUp":
        next = (at <= 0 ? items.length : at) - 1;
        break;
      case "Home":
        if (!slider) next = 0;
        break;
      case "End":
        if (!slider) next = items.length - 1;
        break;
    }
    if (next === null) return;
    e.preventDefault();
    items[next]?.focus();
  }

  function pointerdown(e: Event) {
    const target = e.target as Node;
    // the button closes its menu itself, with the click
    if (!node.contains(target) && !trigger()?.contains(target)) close();
  }

  // in the capture phase: before any handler of the page
  window.addEventListener("keydown", keydown, true);
  window.addEventListener("pointerdown", pointerdown, true);
  // after the page has placed the focus for the view that opened the menu
  void tick().then(() => node.isConnected && node.querySelector<HTMLElement>(ITEMS)?.focus());
  return {
    update(next: () => void) {
      close = next;
    },
    destroy() {
      window.removeEventListener("keydown", keydown, true);
      window.removeEventListener("pointerdown", pointerdown, true);
    },
  };
}
