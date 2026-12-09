/** The short "Copied" / "Couldn't copy" toast: transient, and apart from the notice banner. */
export const toast = $state<{ ok: boolean | null }>({ ok: null });

const SHOWN_MS = 2000;
let timer: ReturnType<typeof setTimeout> | undefined;

export function showCopyToast(ok: boolean): void {
  toast.ok = ok;
  clearTimeout(timer);
  timer = setTimeout(() => (toast.ok = null), SHOWN_MS);
}
