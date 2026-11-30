import { render, text } from "./messages";
import type { Language, Message } from "./types";

/** The page language; components read it, so a change re-renders them. */
export const page = $state<{ language: Language }>({ language: "en" });

export function setLanguage(language: Language): void {
  page.language = language;
  if (typeof document !== "undefined") document.documentElement.lang = language;
}

export function t(id: string, args?: Message["args"]): string {
  return text(page.language, id, args);
}

export function m(message: Message): string {
  return render(page.language, message);
}
