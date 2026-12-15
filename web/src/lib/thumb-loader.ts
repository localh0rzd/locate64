/**
 * Fetches the Thumbnails view's pictures in the order the page needs them, not the order tiles happened to appear.
 *
 * An `<img loading="lazy">` keeps its request going after its tile scrolls away (a removed image is not cancelled), and the
 * browser allows only a few requests to one Server at a time: after a fast scroll or a size change, the tiles in view waited
 * behind ones nobody could see any more. Here every tile asks with a priority (0: in view; more: that many lines away), a
 * few requests run at a time, the most needed goes next, and a tile that goes away cancels its request: a waiting one is
 * dropped, a running one aborted (the Server then drops the job too, if it had not started it).
 *
 * The pictures are kept as object URLs, the least recently used dropped past `cacheSize` once no tile shows them, so a tile
 * scrolled back into view shows its picture at once.
 */

export interface ObjectUrls {
  createObjectURL(blob: Blob): string;
  revokeObjectURL(url: string): void;
}

export interface ThumbTicket {
  /** The tile moved nearer to (or farther from) the view. */
  setPriority(priority: number): void;
  /** The tile went away or wants another picture: nothing is delivered after this. */
  cancel(): void;
}

/** `src` is the picture's object URL, or `null` when there is none (the Server said 204, refused, or could not be reached). */
export type ThumbDone = (src: string | null) => void;

interface Job {
  url: string;
  priority: number;
  order: number;
  done: ThumbDone;
  controller: AbortController | null;
  cancelled: boolean;
}

interface Kept {
  src: string | null;
  /** Tiles showing it now: it is not revoked while any is. */
  users: number;
}

export class ThumbLoader {
  private waiting: Job[] = [];
  private running = new Set<Job>();
  private kept = new Map<string, Kept>();
  private order = 0;
  private pumpQueued = false;
  private closed = false;

  constructor(
    private deps: {
      fetch: typeof fetch;
      /** Unset (or a browser without them): no picture is fetched, tiles keep their placeholder. */
      objectUrls?: ObjectUrls | null;
      concurrency?: number;
      cacheSize?: number;
    },
  ) {}

  request(url: string, priority: number, done: ThumbDone): ThumbTicket {
    const kept = this.kept.get(url);
    if (kept) {
      // the most recently used goes to the end of the map
      this.kept.delete(url);
      this.kept.set(url, kept);
      kept.users++;
      done(kept.src);
      return { setPriority() {}, cancel: once(() => this.release(url)) };
    }
    const job: Job = { url, priority, order: this.order++, done, controller: null, cancelled: false };
    if (!this.deps.objectUrls || this.closed) {
      return { setPriority() {}, cancel() {} };
    }
    this.waiting.push(job);
    this.schedule();
    return {
      setPriority: (p) => void (job.priority = p),
      cancel: () => {
        if (job.cancelled) return;
        job.cancelled = true;
        if (job.controller) {
          // delivered: the tile let go of its picture; running: stop it
          if (this.running.has(job)) job.controller.abort();
          else this.release(url);
        } else {
          this.waiting = this.waiting.filter((j) => j !== job);
        }
      },
    };
  }

  /** The page is going: every request stops, every picture is let go. */
  close(): void {
    this.closed = true;
    this.waiting = [];
    for (const job of this.running) {
      job.cancelled = true;
      job.controller?.abort();
    }
    for (const k of this.kept.values()) if (k.src) this.deps.objectUrls?.revokeObjectURL(k.src);
    this.kept.clear();
  }

  // Once per turn of the event loop: the tiles of one render all ask before the first request is picked.
  private schedule(): void {
    if (this.pumpQueued) return;
    this.pumpQueued = true;
    queueMicrotask(() => {
      this.pumpQueued = false;
      this.pump();
    });
  }

  private pump(): void {
    const limit = this.deps.concurrency ?? 4;
    while (!this.closed && this.running.size < limit && this.waiting.length) {
      let best = 0;
      for (let i = 1; i < this.waiting.length; i++) {
        const j = this.waiting[i];
        const b = this.waiting[best];
        if (j.priority < b.priority || (j.priority === b.priority && j.order < b.order)) best = i;
      }
      const [job] = this.waiting.splice(best, 1);
      void this.run(job);
    }
  }

  private async run(job: Job): Promise<void> {
    const controller = new AbortController();
    job.controller = controller;
    this.running.add(job);
    let src: string | null = null;
    let keep = false;
    try {
      const response = await this.deps.fetch(job.url, { credentials: "same-origin", signal: controller.signal });
      if (response.status === 200) {
        const blob = await response.blob();
        src = this.closed ? null : this.deps.objectUrls!.createObjectURL(blob);
        keep = src !== null;
      } else {
        // 204 (no thumbnail) and a refusal hold for this file; a busy or failing Server is asked again next time
        keep = response.status === 204 || (response.status >= 400 && response.status < 500 && response.status !== 429);
      }
    } catch {
      // aborted, or the Server could not be reached: nothing kept
    } finally {
      this.running.delete(job);
    }
    if (keep && !this.closed) {
      this.kept.set(job.url, { src, users: job.cancelled ? 0 : 1 });
      this.evict();
    }
    if (!job.cancelled && !this.closed) job.done(src);
    else if (!keep && src) this.deps.objectUrls!.revokeObjectURL(src);
    this.schedule();
  }

  private release(url: string): void {
    const kept = this.kept.get(url);
    if (kept && kept.users > 0) kept.users--;
    this.evict();
  }

  private evict(): void {
    const limit = this.deps.cacheSize ?? 600;
    if (this.kept.size <= limit) return;
    for (const [url, k] of this.kept) {
      if (this.kept.size <= limit) break;
      if (k.users > 0) continue;
      if (k.src) this.deps.objectUrls!.revokeObjectURL(k.src);
      this.kept.delete(url);
    }
  }
}

function once(fn: () => void): () => void {
  let done = false;
  return () => {
    if (done) return;
    done = true;
    fn();
  };
}
