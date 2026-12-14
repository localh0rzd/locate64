import { apiUrl, serverKey } from "../base";
import type { Locks } from "./locks";
import { databaseLockName, discardData, userLockName, wipeUserData } from "./wipe";
import {
  ChunkBackend,
  type DirH,
  type StoreKey,
  databaseDir,
  hasStateFiles,
  readState,
  removeDatabase,
  slotOf,
  slotPrefixOf,
  storedBytes,
  writeState,
} from "./opfs";

/** What the Worker needs from the wasm module (the generated `SyncEngine` and the free functions). */
export interface EngineApi {
  engine: {
    begin(slot: string, serverUrl: string, database: string, listJson: string, etag: string | null | undefined, folded: boolean, backend: any): SessionLike;
    restore(slot: string, serverUrl: string, database: string, stateJson: string, backend: any): string;
    forget(slot: string): void;
    forgetPrefix(prefix: string): void;
    isLoaded(slot: string): boolean;
    search(slot: string, query: string, orderJson: string, now: number, zone: string | null | undefined, limit: number): string;
  };
  readListReply(status: number, etag: string | null | undefined, body: Uint8Array): string;
  readChunkReplyKind(status: number): string;
  exportPath(database: string): string;
  chunkPath(hex: string): string;
  liveHashes(stateJson: string): string[];
  /** The state with a new `last_synced` and every other byte as it was (the engine keeps 64-bit numbers exact; JavaScript does not). */
  refreshedState(stateJson: string, lastSynced: number): string;
  collectGarbage(backend: any, live: string[], graceSecs: number): number;
  localHitLimit(): number;
  /** How long an unreferenced Chunk is kept, in seconds (the core's `DEFAULT_GC_GRACE`). */
  gcGraceSecs(): number;
  /** How often the core asks for broken Chunks again before it gives up. */
  repairRounds(): number;
  /** The state format this build reads and writes. */
  stateFormat(): number;
}

export interface SessionLike {
  planned(): string;
  live(): string[];
  missing(): string[];
  accept(hex: string, bytes: Uint8Array): string;
  finish(now: number): string;
  free?(): void;
}

/** Tells every other Worker of the origin that a User's data is being deleted. */
export interface ChannelMessage {
  server: string;
  user: string;
  /** Present: only this Database was discarded. Absent: all of the User's data is being wiped. */
  database?: string;
  /**
   * Present: the data was removed at this moment (Unix ms), and the message only drops
   * what the receiver loaded before then. Absent: stop what runs and drop what is loaded.
   */
  removedAt?: number;
}

export interface Channel {
  post(message: ChannelMessage): void;
  onMessage(listener: (message: ChannelMessage) => void): void;
}

export interface ServiceDeps {
  api: EngineApi;
  root: DirH;
  locks: Locks;
  fetch: typeof fetch;
  /** Milliseconds since the Unix epoch. */
  now: () => number;
  channel?: Channel;
  /**
   * Called around the synchronous work that loads or assembles a Synced index (it blocks every other request of the
   * Worker), so the page can search other Sources on the Server meanwhile.
   */
  busy: (database: string, busy: boolean) => void;
}

export interface SyncRequest {
  key: StoreKey;
  /** The page's base URL (origin plus base path, with a trailing slash). */
  base: string;
  database: string;
  /** Whether the Database has folded names (the Server's `folded_names`). */
  foldedNames: boolean;
}

export type SyncOutcome =
  | { status: "synced"; lastSynced: number; storedBytes: number }
  | { status: "up-to-date"; lastSynced: number; storedBytes: number }
  | { status: "cancelled" }
  /** `lost`: locate64 deleted the stored copy (it was `evicted` or `damaged`) before the sync failed. */
  | { status: "failed"; kind: string; message: { id: string; args?: unknown } | null; lost?: "evicted" | "damaged" };

export type RestoreOutcome =
  | { status: "none" }
  /** Another tab's deletion stopped the restore: nothing was loaded, and nothing is missing. */
  | { status: "cancelled" }
  | { status: "restored"; lastSynced: number; storedBytes: number }
  /** The browser removed Chunks or the state of a Synced index that was stored. */
  | { status: "evicted" }
  /** The state or its Chunks did not match: locate64 deleted the copy. */
  | { status: "damaged" }
  /** A newer build wrote the state; it is left as it is and not loaded. */
  | { status: "newer-build" };

export interface SearchRequest {
  key: StoreKey;
  database: string;
  query: string;
  order: unknown;
  /** Unix seconds. */
  now: number;
  zone: string | null;
}

export interface LocalAnswer {
  hits: unknown[];
  capped: boolean;
}

/** An engine or search failure with the engine's `kind`. */
export class ServiceError extends Error {
  constructor(
    readonly kind: string,
    readonly detail: { id: string; args?: unknown } | null = null,
  ) {
    super(kind);
  }
}

const FETCH_CONCURRENCY = 4;

/** What a stored state says, as far as this module needs it. */
interface StateHead {
  format?: number;
  etag?: string | null;
  last_synced: number;
  chunk_list?: unknown;
}

function stateHead(text: string): StateHead | null {
  try {
    const parsed = JSON.parse(text) as StateHead;
    return parsed && typeof parsed === "object" ? parsed : null;
  } catch {
    return null;
  }
}

/** Identifies the index a state describes: the Server's ETag, or the Chunk list itself when it sent none. */
function versionOf(head: StateHead | null): string {
  if (!head) return "";
  return head.etag ?? JSON.stringify(head.chunk_list ?? null);
}

interface Held {
  /** When this Worker loaded it (Unix ms), to tell a late message about an older removal from one about this index. */
  loadedAt: number;
  lastSynced: number;
  /** The `versionOf` the state had when the engine loaded it. */
  version: string;
}

interface Running {
  key: StoreKey;
  database: string | null;
  controller: AbortController;
}

function isAbort(e: unknown): boolean {
  return (e as { name?: string })?.name === "AbortError";
}

/** The engine throws `Error`s whose message is its error JSON. */
export function engineError(e: unknown): ServiceError {
  if (e instanceof ServiceError) return e;
  const name = (e as { name?: string })?.name;
  if (name === "QuotaExceededError") return new ServiceError("quota");
  try {
    const parsed = JSON.parse((e as Error).message) as { kind?: string; message?: { id: string; args?: unknown } };
    if (typeof parsed.kind === "string") return new ServiceError(parsed.kind, parsed.message ?? null);
  } catch {
    // not the engine's JSON
  }
  return new ServiceError("other");
}

/**
 * The Worker's logic: syncing Databases into OPFS, loading them again at
 * start-up, searching them, and deleting them. Everything it persists is under
 * `StoreKey` (Server and User), so Users never see each other's data.
 *
 * Writes go in this order: Chunks (each verified by the engine against its
 * hash before it is stored), then the state file, then old Chunks are
 * collected. A tab killed anywhere leaves either the previous state with its
 * Chunks, or the new state with all of its Chunks; a Chunk cut short is never
 * accepted (the engine checks every Chunk against its hash when assembling and
 * repairs the ones that fail).
 */
export class SyncService {
  private running = new Set<Running>();
  /** Slots whose Synced index this Worker loaded: when it was last synced (Unix seconds) and which version it is. */
  private loaded = new Map<string, Held>();
  /** Slots whose loaded index was dropped because it was deleted (here or in another tab); cleared when one loads again. */
  private removed = new Set<string>();

  constructor(private deps: ServiceDeps) {
    deps.channel?.onMessage((m) => {
      const key = { server: m.server, user: m.user };
      if (m.removedAt !== undefined) this.dropLoadedBefore(key, m.database, m.removedAt);
      else if (m.database === undefined) this.dropUser(key);
      else this.dropDatabase(key, m.database);
    });
  }

  private markLoaded(slot: string, head: StateHead | null, lastSynced: number): void {
    this.removed.delete(slot);
    this.loaded.set(slot, { loadedAt: this.deps.now(), lastSynced, version: versionOf(head) });
  }

  /** Drops the indexes this Worker loaded no later than `removedAt` (they were deleted); later ones are another sync's. */
  private dropLoadedBefore(key: StoreKey, database: string | undefined, removedAt: number): void {
    const prefix = slotPrefixOf(key);
    for (const [slot, held] of [...this.loaded]) {
      const mine = database === undefined ? slot.startsWith(prefix) : slot === slotOf(key, database);
      if (!mine || held.loadedAt > removedAt) continue;
      this.removed.add(slot);
      this.loaded.delete(slot);
      try {
        this.deps.api.engine.forget(slot);
      } catch {
        // the slot is already gone from `loaded`, so it is never searched
      }
    }
  }

  private begin(key: StoreKey, database: string | null, outer?: AbortSignal): Running {
    const controller = new AbortController();
    outer?.addEventListener("abort", () => controller.abort(), { once: true });
    if (outer?.aborted) controller.abort();
    const entry = { key, database, controller };
    this.running.add(entry);
    return entry;
  }

  private abortRunning(key: StoreKey, database: string | null): void {
    for (const r of this.running) {
      if (r.key.server === key.server && r.key.user === key.user && (database === null || r.database === database)) r.controller.abort();
    }
  }

  private userLock(key: StoreKey): Promise<string> {
    return userLockName(key);
  }

  private async databaseLock(key: StoreKey, database: string): Promise<string> {
    return databaseLockName(key, database);
  }

  /** Runs `work` with the User's data safe from a wipe and the Database's files to ourselves. */
  private async withDatabase<T>(key: StoreKey, database: string, signal: AbortSignal, work: () => Promise<T>): Promise<T> {
    const user = await this.userLock(key);
    const db = await this.databaseLock(key, database);
    return this.deps.locks.request(user, "shared", signal, () => this.deps.locks.request(db, "exclusive", signal, work));
  }

  private forgetSlot(key: StoreKey, database: string): void {
    const slot = slotOf(key, database);
    this.loaded.delete(slot);
    try {
      this.deps.api.engine.forget(slot);
    } catch {
      // A failing engine must not keep the files from being deleted.
    }
  }

  private dropDatabase(key: StoreKey, database: string): void {
    this.abortRunning(key, database);
    if (this.loaded.has(slotOf(key, database))) this.removed.add(slotOf(key, database));
    this.forgetSlot(key, database);
  }

  /** The index this Worker holds for a slot, only when the engine still has it too. */
  private held(slot: string): Held | undefined {
    const held = this.loaded.get(slot);
    if (!held) return undefined;
    let inEngine = false;
    try {
      inEngine = this.deps.api.engine.isLoaded(slot);
    } catch {
      // treated as not loaded
    }
    return inEngine ? held : undefined;
  }

  private dropUser(key: StoreKey): void {
    this.abortRunning(key, null);
    const prefix = slotPrefixOf(key);
    this.deps.api.engine.forgetPrefix(prefix);
    for (const slot of [...this.loaded.keys()]) {
      if (!slot.startsWith(prefix)) continue;
      this.loaded.delete(slot);
      this.removed.add(slot);
    }
  }

  /** Syncs one Database. Progress is 0 to 100, as the engine counts it. */
  async sync(request: SyncRequest, outer: AbortSignal | undefined, onProgress: (percent: number) => void): Promise<SyncOutcome> {
    const run = this.begin(request.key, request.database, outer);
    const lost: { how?: "evicted" | "damaged" } = {};
    const withLost = (outcome: SyncOutcome): SyncOutcome => (outcome.status === "failed" && lost.how ? { ...outcome, lost: lost.how } : outcome);
    try {
      return withLost(
        await this.withDatabase(request.key, request.database, run.controller.signal, () => this.syncLocked(request, run.controller.signal, onProgress, lost)),
      );
    } catch (e) {
      if (isAbort(e) || run.controller.signal.aborted) return { status: "cancelled" };
      const err = engineError(e);
      return withLost({ status: "failed", kind: err.kind, message: err.detail });
    } finally {
      this.running.delete(run);
    }
  }

  private async fetchBytes(url: string, signal: AbortSignal, headers?: Record<string, string>): Promise<{ status: number; etag: string | null; body: Uint8Array }> {
    let response: Response;
    try {
      // Never the HTTP cache: Chunks are `immutable`, and a bad or signed-out copy must not outlive the sync.
      response = await this.deps.fetch(url, { credentials: "same-origin", cache: "no-store", signal, ...(headers ? { headers } : {}) });
    } catch (e) {
      if (isAbort(e) || signal.aborted) throw e;
      throw new ServiceError("network");
    }
    try {
      return { status: response.status, etag: response.headers.get("ETag"), body: new Uint8Array(await response.arrayBuffer()) };
    } catch (e) {
      if (isAbort(e) || signal.aborted) throw e;
      throw new ServiceError("network");
    }
  }

  /** Fails with `other-user` unless the session still belongs to `key.user` (another tab may have signed in as someone else). */
  private async verifyUser(base: string, key: StoreKey, signal: AbortSignal): Promise<void> {
    const got = await this.fetchBytes(apiUrl(base, "api/v1/user"), signal);
    if (got.status === 401) throw new ServiceError("signed-out");
    if (got.status !== 200) throw new ServiceError("network");
    let who: { username?: unknown; guest?: unknown };
    try {
      who = JSON.parse(new TextDecoder().decode(got.body)) as { username?: unknown; guest?: unknown };
    } catch {
      throw new ServiceError("network");
    }
    // No session, or the Guest (a Server with guest access answers a missing cookie so): the User is not there, but nobody else is either.
    if (who.guest === true) throw new ServiceError("signed-out");
    if (who.username !== key.user) throw new ServiceError("other-user");
  }

  /** Whether the state was written by a build newer than this one (which must leave it alone). */
  private isNewer(head: StateHead | null): boolean {
    return typeof head?.format === "number" && head.format > this.deps.api.stateFormat();
  }

  /**
   * Loads the saved state into the engine from its Chunks. A state this build
   * cannot read is deleted as damaged, except one from a newer build, which is
   * left alone.
   */
  private async loadStored(
    dir: DirH,
    key: StoreKey,
    database: string,
    base: string,
    saved: { text: string },
    signal: AbortSignal,
  ): Promise<{ status: "restored"; lastSynced: number } | { status: "evicted" } | { status: "damaged" } | { status: "newer-build" }> {
    const { api, root } = this.deps;
    const slot = slotOf(key, database);
    const head = stateHead(saved.text);
    if (this.isNewer(head)) return { status: "newer-build" };
    const backend = await ChunkBackend.open(dir, false);
    try {
      let live: string[] | null = null;
      let outcome: "evicted" | "damaged" = "damaged";
      try {
        live = api.liveHashes(saved.text);
      } catch {
        // damaged
      }
      if (live) {
        await backend.prepare(live, false);
        // A wipe or discard announced while the Chunks were being opened: loading now would bring a deleted index back.
        signal.throwIfAborted();
        const answer = this.whileBusy(database, () => JSON.parse(api.engine.restore(slot, serverKey(base), database, saved.text, backend)) as { status: string });
        if (answer.status === "restored" && head) {
          this.markLoaded(slot, head, head.last_synced);
          return { status: "restored", lastSynced: head.last_synced };
        }
        // Chunks the browser took away are its doing; anything else (a state or Chunks that do not match) is damage.
        if (answer.status === "evicted") outcome = "evicted";
      }
      this.forgetSlot(key, database);
      await backend.close();
      await removeDatabase(root, key, database);
      return { status: outcome };
    } finally {
      await backend.close();
    }
  }

  private async syncLocked(request: SyncRequest, signal: AbortSignal, onProgress: (percent: number) => void, lost: { how?: "evicted" | "damaged" }): Promise<SyncOutcome> {
    const { api, root } = this.deps;
    const { key, database } = request;
    const slot = slotOf(key, database);
    const serverUrl = serverKey(request.base);
    const listUrl = apiUrl(request.base, api.exportPath(encodeURIComponent(database)).replace(/^\//, ""));

    for (let attempt = 0; attempt < 2; attempt++) {
      signal.throwIfAborted();
      const existing = await databaseDir(root, key, database, false);
      let saved = existing ? await readState(existing) : null;
      let head = saved ? stateHead(saved.text) : null;
      if (this.isNewer(head)) return { status: "failed", kind: "newer-build", message: null };
      let held = this.held(slot);
      if (held && (!saved || held.version !== versionOf(head))) {
        // Another tab changed what is stored since this one loaded it: what this tab holds is not what the saved ETag names.
        if (saved && existing) {
          const loaded = await this.loadStored(existing, key, database, request.base, saved, signal);
          if (loaded.status === "newer-build") return { status: "failed", kind: "newer-build", message: null };
          if (loaded.status === "evicted" || loaded.status === "damaged") {
            lost.how = loaded.status;
            saved = null;
            head = null;
          }
        } else {
          this.forgetSlot(key, database);
        }
        held = this.held(slot);
      }
      // Ask whether the Server's list changed only when we hold exactly what the saved state names.
      const savedEtag = held && saved ? head?.etag : null;
      const listed = await this.fetchBytes(listUrl, signal, savedEtag ? { "If-None-Match": savedEtag } : undefined);
      const reply = JSON.parse(api.readListReply(listed.status, listed.etag, listed.body)) as
        | { result: "fresh"; list: string; etag: string | null }
        | { result: "not-modified" }
        | { result: "error"; kind: string };
      if (reply.result === "error") {
        if (reply.kind === "access-withdrawn") {
          // Only if the Server says this is still the User it refused: another User's session, or a proxy that answers 404 to everything, must not delete it.
          await this.verifyUser(request.base, key, signal);
          // The Synced index lives only while access does.
          if (this.loaded.has(slot)) this.removed.add(slot);
          this.forgetSlot(key, database);
          await removeDatabase(root, key, database);
          this.deps.channel?.post({ server: key.server, user: key.user, database, removedAt: this.deps.now() });
        }
        return { status: "failed", kind: reply.kind, message: null };
      }

      if (reply.result === "not-modified") {
        const refreshedFrom = existing && saved && held ? saved : null;
        if (existing && refreshedFrom) {
          await this.verifyUser(request.base, key, signal);
          const refreshed = this.touchState(refreshedFrom.text);
          signal.throwIfAborted();
          await writeState(existing, refreshed.text);
          if (signal.aborted || !this.deps.api.engine.isLoaded(slot)) return { status: "cancelled" };
          this.markLoaded(slot, head, refreshed.lastSynced);
          return { status: "up-to-date", lastSynced: refreshed.lastSynced, storedBytes: await storedBytes(root, key, database) };
        }
        // "Unchanged" for a state we did not offer an ETag for: the Server is not following the protocol.
        return { status: "failed", kind: "other", message: null };
      }

      await this.verifyUser(request.base, key, signal);
      const outcome = await this.fetchAndSwap(request, slot, serverUrl, reply, signal, onProgress);
      if (outcome !== "version-gone") return outcome;
    }
    return { status: "failed", kind: "version-gone", message: null };
  }

  private touchState(text: string): { text: string; lastSynced: number } {
    const lastSynced = Math.floor(this.deps.now() / 1000);
    return { text: this.deps.api.refreshedState(text, lastSynced), lastSynced };
  }

  private async fetchAndSwap(
    request: SyncRequest,
    slot: string,
    serverUrl: string,
    list: { list: string; etag: string | null },
    signal: AbortSignal,
    onProgress: (percent: number) => void,
  ): Promise<SyncOutcome | "version-gone"> {
    const { api, root } = this.deps;
    const { key, database } = request;
    // Nothing is created before the Server has handed over a list: a signed-out session never gets this far.
    const dir = (await databaseDir(root, key, database, true))!;
    const old = await readState(dir);
    const backend = await ChunkBackend.open(dir, true);
    try {
      const session = api.engine.begin(slot, serverUrl, database, list.list, list.etag, request.foldedNames, backend);
      try {
        const planned = JSON.parse(session.planned()) as { percent?: number | null };
        if (typeof planned.percent === "number") onProgress(planned.percent);

        let gone = false;
        const fetchInto = async (hashes: string[]): Promise<void> => {
          await backend.prepare(hashes, true);
          let next = 0;
          const worker = async () => {
            while (next < hashes.length && !gone) {
              const hex = hashes[next++]!;
              for (;;) {
                signal.throwIfAborted();
                const got = await this.fetchBytes(apiUrl(request.base, api.chunkPath(hex).replace(/^\//, "")), signal);
                const kind = api.readChunkReplyKind(got.status);
                if (kind === "version-gone") {
                  gone = true;
                  return;
                }
                if (kind !== "ok") throw new ServiceError(kind);
                signal.throwIfAborted();
                const accepted = JSON.parse(session.accept(hex, got.body)) as { result: string; percent?: number | null };
                // The core asks again for a rejected Chunk, and fails the sync (corrupt-chunk) after its own limit.
                if (accepted.result === "rejected") continue;
                if (typeof accepted.percent === "number") onProgress(accepted.percent);
                backend.release(hex);
                break;
              }
            }
          };
          await Promise.all(Array.from({ length: Math.min(FETCH_CONCURRENCY, hashes.length) }, worker));
        };

        await fetchInto(session.missing());
        if (gone) return "version-gone";
        // The Chunks were fetched under this session's cookie; make sure it is still the User's before anything is kept.
        try {
          await this.verifyUser(request.base, key, signal);
        } catch (e) {
          if (engineError(e).kind === "other-user") await this.dropFetched(backend, key, database, old);
          throw e;
        }
        for (let round = 0; ; round++) {
          signal.throwIfAborted();
          // Assembling reads every Chunk of the index, the ones we already had and the ones just written.
          await backend.prepare(session.live(), false);
          // Same as before a restore: a deletion announced meanwhile must not be assembled and swapped in.
          signal.throwIfAborted();
          const finished = this.whileBusy(database, () => JSON.parse(session.finish(Math.floor(this.deps.now() / 1000)))) as {
            result: "swapped" | "incomplete" | "repair";
            state?: string;
            hashes?: string[];
            percent?: number | null;
          };
          if (finished.result === "swapped") {
            // The Chunks are whole: now (and only now) the state that names them replaces the old one.
            signal.throwIfAborted();
            const lastSynced = (JSON.parse(finished.state!) as { last_synced: number }).last_synced;
            await writeState(dir, finished.state!);
            if (signal.aborted || !api.engine.isLoaded(slot)) return { status: "cancelled" };
            this.markLoaded(slot, stateHead(finished.state!), lastSynced);
            this.collect(backend, finished.state!);
            await backend.close();
            return { status: "synced", lastSynced, storedBytes: await storedBytes(root, key, database) };
          }
          // The core gives up by itself after its repair rounds; this only keeps a misbehaving engine from looping.
          if (round > api.repairRounds() + 1) throw new ServiceError("assemble");
          if (typeof finished.percent === "number") onProgress(finished.percent);
          await fetchInto(finished.hashes ?? []);
          if (gone) return "version-gone";
        }
      } finally {
        session.free?.();
      }
    } catch (e) {
      throw this.storeFailure(e, backend);
    } finally {
      await backend.close();
    }
  }

  /** Runs blocking engine work, reporting the Worker busy with `database` until it ends (or throws). */
  private whileBusy<T>(database: string, work: () => T): T {
    this.deps.busy(database, true);
    try {
      return work();
    } finally {
      this.deps.busy(database, false);
    }
  }

  /** A write the disk refused is reported as what it was (a full disk), not as the engine's generic store failure. */
  private storeFailure(e: unknown, backend: ChunkBackend): unknown {
    if (isAbort(e) || e instanceof ServiceError || backend.failure === null) return e;
    if (engineError(e).kind !== "store") return e;
    const original = engineError(backend.failure);
    return original.kind === "quota" ? original : e;
  }

  /** Drops what a sync fetched for the wrong person: the new Chunks, and the Database itself when nothing was stored before. */
  private async dropFetched(backend: ChunkBackend, key: StoreKey, database: string, old: { text: string } | null): Promise<void> {
    const { api, root } = this.deps;
    if (old) {
      try {
        api.collectGarbage(backend, api.liveHashes(old.text), 0);
      } catch {
        // the next sync collects what is left
      }
      await backend.close();
    } else {
      await backend.close();
      await removeDatabase(root, key, database);
    }
  }

  private collect(backend: ChunkBackend, state: string): void {
    const { api } = this.deps;
    try {
      api.collectGarbage(backend, api.liveHashes(state), api.gcGraceSecs());
    } catch {
      // Leftover Chunks only take space; the next sync collects them.
    }
  }

  /** Loads a Database's saved Synced index into the engine, from the Chunks, without the network. */
  async restore(request: { key: StoreKey; base: string; database: string }, outer?: AbortSignal): Promise<RestoreOutcome> {
    const { root } = this.deps;
    const { key, database } = request;
    const run = this.begin(key, database, outer);
    try {
      return await this.withDatabase(key, database, run.controller.signal, async () => {
        const dir = await databaseDir(root, key, database, false);
        const saved = dir ? await readState(dir) : null;
        const slot = slotOf(key, database);
        if (!dir || !saved) {
          // Chunks without a state are a first sync that never finished: nothing was synced, but the Chunks keep.
          this.forgetSlot(key, database);
          // State files with none whole: a copy that was written and is damaged, which is deleted.
          if (dir && (await hasStateFiles(dir))) {
            await removeDatabase(root, key, database);
            return { status: "damaged" };
          }
          return { status: "none" };
        }
        const head = stateHead(saved.text);
        const held = this.held(slot);
        if (held && head && held.version === versionOf(head)) {
          return { status: "restored", lastSynced: head.last_synced, storedBytes: await storedBytes(root, key, database) };
        }
        const loaded = await this.loadStored(dir, key, database, request.base, saved, run.controller.signal);
        if (loaded.status === "restored") return { ...loaded, storedBytes: await storedBytes(root, key, database) };
        return loaded;
      });
    } catch (e) {
      if (isAbort(e) || run.controller.signal.aborted) return { status: "cancelled" };
      throw engineError(e);
    } finally {
      this.running.delete(run);
    }
  }

  /**
   * Stops a running sync of a Database, deletes its Chunks and state, and forgets its Synced index.
   * A discard is never cancelled: a caller that falls back to deleting itself must not do it
   * because another discard aborted this one (that could delete a newer sync's data).
   */
  async discard(request: { key: StoreKey; database: string }): Promise<void> {
    const { key, database } = request;
    this.dropDatabase(key, database);
    await discardData(
      {
        root: this.deps.root,
        locks: this.deps.locks,
        now: this.deps.now,
        announce: (k, db, removedAt) => this.deps.channel?.post({ server: k.server, user: k.user, ...(db !== undefined ? { database: db } : {}), ...(removedAt !== undefined ? { removedAt } : {}) }),
      },
      key,
      database,
    );
    // A restore that ran between the forget above and the lock cannot have loaded it: it waited for the lock too.
    this.forgetSlot(key, database);
  }

  /** Deletes everything a User has stored on a Server, and stops what is running for them (also in other tabs). */
  async wipe(key: StoreKey): Promise<void> {
    await wipeUserData(
      {
        root: this.deps.root,
        locks: this.deps.locks,
        now: this.deps.now,
        announce: (k, removedAt) => {
          this.deps.channel?.post({ server: k.server, user: k.user, ...(removedAt !== undefined ? { removedAt } : {}) });
          if (removedAt === undefined) this.dropUser(k);
        },
      },
      key,
    );
    this.dropUser(key);
  }

  /** Bytes a Database's Chunks take in this browser. */
  stored(request: { key: StoreKey; database: string }): Promise<number> {
    return storedBytes(this.deps.root, request.key, request.database);
  }

  /** Searches a Database's Synced index. Throws a `ServiceError` of kind `no-index` when none is loaded. */
  search(request: SearchRequest): LocalAnswer {
    const { api } = this.deps;
    try {
      const answer = api.engine.search(
        slotOf(request.key, request.database),
        request.query,
        JSON.stringify(request.order),
        request.now,
        request.zone,
        api.localHitLimit(),
      );
      return JSON.parse(answer) as LocalAnswer;
    } catch (e) {
      const err = engineError(e);
      // Told apart from an index the browser lost: this one was deleted on purpose, and the model needs no warning for it.
      if (err.kind === "no-index" && this.removed.has(slotOf(request.key, request.database))) throw new ServiceError("index-removed");
      throw err;
    }
  }

  /** Whether a Database's Synced index is loaded. */
  isLoaded(key: StoreKey, database: string): boolean {
    return this.held(slotOf(key, database)) !== undefined;
  }
}
