import type { ModelEvent } from "./types";

export interface KeyLike {
  key: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}

/** The model's name for a key, or `null` for keys it has no use for (Shift, F5, dead keys …). */
function modelKey(key: string): unknown {
  switch (key) {
    case " ":
      return "Space";
    case "Enter":
      return "Enter";
    case "Escape":
      return "Escape";
    case "ArrowUp":
      return "Up";
    case "ArrowDown":
      return "Down";
    case "F10":
      return "F10";
    case "ContextMenu":
      return "Menu";
    default:
      return [...key].length === 1 ? { Char: key.toLowerCase() } : null;
  }
}

/**
 * The `KeyPressed` event for a key press, or `null` for keys the model has no
 * use for. Only the key's name and modifiers are translated; what the key
 * means (focus moves, shortcuts, Esc cancelling a stream) is the model's call.
 */
export function keyEvent(e: KeyLike): ModelEvent | null {
  const key = modelKey(e.key);
  if (key === null) return null;
  return { KeyPressed: { key, modifiers: { ctrl: e.ctrlKey, shift: e.shiftKey, alt: e.altKey, meta: e.metaKey } } };
}
