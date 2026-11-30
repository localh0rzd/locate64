/**
 * Which Update ends were already told to the User while one event is
 * handled: the search window's model and Settings both see the event and both
 * ask for a notice, but the User is told once (as the desktop host shows one
 * notification per Update end).
 */
export class UpdateEnds {
  private told = new Set<string>();

  /** Runs the work that sends one event to the models; what was told lasts only as long as the work. */
  during<T>(work: () => T): T {
    this.told.clear();
    try {
      return work();
    } finally {
      this.told.clear();
    }
  }

  /** Whether this Update end is new since `next()`; the User is told only then. */
  first(server: string | null, database: string, outcome: string): boolean {
    const key = JSON.stringify([server, database, outcome]);
    if (this.told.has(key)) return false;
    this.told.add(key);
    return true;
  }
}
