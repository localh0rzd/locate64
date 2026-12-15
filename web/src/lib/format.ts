import type { Language } from "./types";

/** A modified/created time (Unix seconds) in the browser's own time zone and the page language. */
export function formatDate(language: Language, unixSeconds: number): string {
  return new Intl.DateTimeFormat(language, { dateStyle: "medium", timeStyle: "short" }).format(new Date(unixSeconds * 1000));
}

/** The time of day of a Unix-seconds time, in the browser's own time zone and the page language. */
export function formatTime(language: Language, unixSeconds: number): string {
  return new Intl.DateTimeFormat(language, { timeStyle: "medium" }).format(new Date(unixSeconds * 1000));
}

/** The short date of a phone row. */
export function formatDay(language: Language, unixSeconds: number): string {
  return new Intl.DateTimeFormat(language, { dateStyle: "medium" }).format(new Date(unixSeconds * 1000));
}

/** Splits `text` at the model's `[start, end]` byte ranges into runs, marking the matched ones. Ranges are UTF-8 byte offsets. */
export function highlight(text: string, ranges: [number, number][]): { text: string; match: boolean }[] {
  const bytes = new TextEncoder().encode(text);
  const decoder = new TextDecoder();
  const runs: { text: string; match: boolean }[] = [];
  let at = 0;
  for (const [start, end] of ranges) {
    const s = Math.min(Math.max(start, at), bytes.length);
    const e = Math.min(Math.max(end, s), bytes.length);
    if (s > at) runs.push({ text: decoder.decode(bytes.slice(at, s)), match: false });
    if (e > s) runs.push({ text: decoder.decode(bytes.slice(s, e)), match: true });
    at = e;
  }
  if (at < bytes.length) runs.push({ text: decoder.decode(bytes.slice(at)), match: false });
  return runs;
}
