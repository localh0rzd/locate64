import type { SaveMark } from "./types";

/** How long "✓ Saved" is shown; the stylesheet fades it out at the end of this. */
export const SHOW_MS = 2000;

/** The context the `SaveMark` components read. */
export const SAVE_MARKS = Symbol("save-marks");
export interface SaveMarksContext {
  tracker: SavedTracker;
  of(id: string): SaveMark | undefined;
}

/**
 * Which saves are still to be shown. The model keeps no time: a mark stays in its view until the value changes, and
 * every save has a new `seq`. So this is told every view, also of marks no control draws, keeps the highest `seq` of
 * them, and shows a newer one for `SHOW_MS`. One per model (a new model counts from 1 again).
 */
export class SavedTracker {
  private highest = 0;
  private saving = new Set<string>();
  private timers = new Map<string, ReturnType<typeof setTimeout>>();
  private quiet: ReturnType<typeof setTimeout> | undefined;

  /** The saves to show, by mark id: which one, and since when. */
  shown = $state<Record<string, { seq: number; at: number }>>({});
  /** What a screen reader is told: once for what one view brings, not once a mark. */
  announcement = $state<"" | "ui-settings-saving" | "ui-settings-saved-announce">("");

  observe(marks: Record<string, SaveMark>): void {
    const saving = new Set<string>();
    let top = this.highest;
    let started = false;
    let landed = false;
    for (const [id, mark] of Object.entries(marks)) {
      if (mark.state === "saving") {
        saving.add(id);
        started ||= !this.saving.has(id);
      } else if (mark.seq > this.highest) {
        landed = true;
        top = Math.max(top, mark.seq);
        this.show(id, mark.seq);
      }
    }
    this.highest = top;
    this.saving = saving;
    if (landed) this.announce("ui-settings-saved-announce");
    else if (started) this.announce("ui-settings-saving");
  }

  close(): void {
    for (const timer of this.timers.values()) clearTimeout(timer);
    this.timers.clear();
    clearTimeout(this.quiet);
  }

  private show(id: string, seq: number): void {
    clearTimeout(this.timers.get(id));
    this.shown[id] = { seq, at: Date.now() };
    this.timers.set(
      id,
      setTimeout(() => {
        this.timers.delete(id);
        delete this.shown[id];
      }, SHOW_MS),
    );
  }

  private announce(what: "ui-settings-saving" | "ui-settings-saved-announce"): void {
    clearTimeout(this.quiet);
    this.announcement = what;
    this.quiet = setTimeout(() => (this.announcement = ""), SHOW_MS);
  }
}
