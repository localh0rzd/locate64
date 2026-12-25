/** What the web app's dialogs share: Tab stays inside, and a click beside one closes it. */

const FOCUSABLE = "button, input, select, textarea, summary, a[href], video[controls], [tabindex]:not([tabindex='-1'])";

/** Whether the element is on screen: not hidden, and not inside a closed details (its summary is). */
function rendered(el: HTMLElement, within: HTMLElement): boolean {
  for (let n: HTMLElement | null = el; n && n !== within; n = n.parentElement) {
    if (n.hasAttribute("hidden") || n.hasAttribute("inert")) return false;
    const style = getComputedStyle(n);
    if (style.display === "none" || style.visibility === "hidden") return false;
    const parent: HTMLElement | null = n.parentElement;
    if (parent instanceof HTMLDetailsElement && !parent.open && !(n.tagName === "SUMMARY" && parent.querySelector(":scope > summary") === n)) return false;
  }
  return true;
}

/**
 * Whether another dialog is over the element's (`inert` on it or above): its keys are then not its own. The property, as jsdom does not
 * reflect it as an attribute.
 */
export function isInert(el: HTMLElement): boolean {
  for (let n: HTMLElement | null = el; n; n = n.parentElement) if (n.inert) return true;
  return false;
}

/** Given a Tab keydown: wraps the focus at the dialog's ends, and brings it back in when it is outside. */
export function trapTab(e: KeyboardEvent, dialog: HTMLElement): void {
  const items = [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => !el.hasAttribute("disabled") && rendered(el, dialog));
  if (items.length === 0) {
    e.preventDefault();
    return;
  }
  const first = items[0]!;
  const last = items[items.length - 1]!;
  const active = document.activeElement;
  let to: HTMLElement | null = null;
  if (!active || !dialog.contains(active)) to = e.shiftKey ? last : first;
  else if (e.shiftKey && (active === first || active === dialog)) to = last;
  else if (!e.shiftKey && active === last) to = first;
  if (to) {
    e.preventDefault();
    to.focus();
  }
}

/** For the backdrop of a dialog (`use:`): a click closes only when it began there too, so a drag from a field ending there does not. */
export function closeOnBackdrop(node: HTMLElement, onclose: () => void) {
  let close = onclose;
  let downOnBackdrop = false;
  const down = (e: Event) => (downOnBackdrop = e.target === node);
  const click = (e: Event) => {
    const outside = downOnBackdrop && e.target === node;
    downOnBackdrop = false;
    if (outside) close();
  };
  node.addEventListener("pointerdown", down);
  node.addEventListener("click", click);
  return {
    update(next: () => void) {
      close = next;
    },
    destroy() {
      node.removeEventListener("pointerdown", down);
      node.removeEventListener("click", click);
    },
  };
}
