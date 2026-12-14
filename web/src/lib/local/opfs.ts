/**
 * Where a User's Synced indexes live in the browser: the Origin Private File
 * System, one directory per Server origin (plus base path) and User, one per
 * Database below it:
 *
 *   locate64-sync/<h(server)>/<h(user)>/<h(database)>/chunks/<hash>   Chunks, named by hash
 *   locate64-sync/<h(server)>/<h(user)>/<h(database)>/state.<seq>     the saved state (Chunk list, ETag, last synced)
 *
 * `h` is SHA-256, so every name is legal whatever the User or Database is
 * called, and two keys never share a directory. Two Users of one browser never
 * see each other's data because every call carries the `StoreKey` and nothing
 * lists across users; signing out removes the User's directory.
 *
 * The API types below are the structural subset used here, so tests can fake them.
 */

export interface SyncAccess {
  read(buffer: Uint8Array, options?: { at: number }): number;
  write(buffer: Uint8Array, options?: { at: number }): number;
  truncate(size: number): void;
  getSize(): number;
  flush(): void;
  close(): void;
}

export interface FileLike {
  size: number;
  lastModified: number;
}

export interface FileH {
  kind: "file";
  name: string;
  getFile(): Promise<FileLike>;
  createSyncAccessHandle(): Promise<SyncAccess>;
}

export interface DirH {
  kind: "directory";
  name: string;
  getDirectoryHandle(name: string, options?: { create?: boolean }): Promise<DirH>;
  getFileHandle(name: string, options?: { create?: boolean }): Promise<FileH>;
  removeEntry(name: string, options?: { recursive?: boolean }): Promise<void>;
  entries(): AsyncIterable<[string, DirH | FileH]>;
}

/** The Server (origin plus base path) and the User that own some data. The Guest has no key. */
export interface StoreKey {
  server: string;
  user: string;
}

export const ROOT_NAME = "locate64-sync";

const hashes = new Map<string, Promise<string>>();

/** SHA-256 of `text` as hex (the directory name for it). */
export function nameOf(text: string): Promise<string> {
  let found = hashes.get(text);
  if (!found) {
    found = crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)).then((d) =>
      Array.from(new Uint8Array(d), (b) => b.toString(16).padStart(2, "0")).join(""),
    );
    hashes.set(text, found);
  }
  return found;
}

/** The slot (the engine's key of one Synced index in memory) of a Database; prefix-free per User. */
export function slotOf(key: StoreKey, database: string): string {
  return JSON.stringify([key.server, key.user, database]);
}

/** What every slot of one User starts with. */
export function slotPrefixOf(key: StoreKey): string {
  return JSON.stringify([key.server, key.user]).slice(0, -1) + ",";
}

function isNotFound(e: unknown): boolean {
  return (e as { name?: string })?.name === "NotFoundError" || (e as { name?: string })?.name === "TypeMismatchError";
}

/** The directory of a User, `null` when it does not exist and `create` is off. */
export async function userDir(root: DirH, key: StoreKey, create: boolean): Promise<DirH | null> {
  try {
    const top = await root.getDirectoryHandle(ROOT_NAME, { create });
    const server = await top.getDirectoryHandle(await nameOf(key.server), { create });
    return await server.getDirectoryHandle(await nameOf(key.user), { create });
  } catch (e) {
    if (!create && isNotFound(e)) return null;
    throw e;
  }
}

/** The directory of one Database of a User. */
export async function databaseDir(root: DirH, key: StoreKey, database: string, create: boolean): Promise<DirH | null> {
  const user = await userDir(root, key, create);
  if (!user) return null;
  try {
    return await user.getDirectoryHandle(await nameOf(database), { create });
  } catch (e) {
    if (!create && isNotFound(e)) return null;
    throw e;
  }
}

/** How long a removal waits for the browser to close the handles of an ended Worker, and how often it tries. */
const REMOVE_PATIENCE_MS = 2_000;
const REMOVE_RETRY_MS = 50;

/**
 * Removes an entry. After a Worker is terminated the browser frees its Web
 * Locks before its access handles, so for a moment `removeEntry` fails with
 * `NoModificationAllowedError`; that is retried for a short while.
 */
async function removeIfThere(dir: DirH, name: string): Promise<void> {
  for (let waited = 0; ; waited += REMOVE_RETRY_MS) {
    try {
      await dir.removeEntry(name, { recursive: true });
      return;
    } catch (e) {
      if (isNotFound(e)) return;
      if ((e as { name?: string })?.name !== "NoModificationAllowedError" || waited >= REMOVE_PATIENCE_MS) throw e;
    }
    await new Promise((r) => setTimeout(r, REMOVE_RETRY_MS));
  }
}

/** Deletes one Database's Chunks and state. */
export async function removeDatabase(root: DirH, key: StoreKey, database: string): Promise<void> {
  const user = await userDir(root, key, false);
  if (user) await removeIfThere(user, await nameOf(database));
}

/** Deletes everything one User has stored for a Server. The caller holds the User's lock. */
export async function removeUser(root: DirH, key: StoreKey): Promise<void> {
  let top: DirH;
  try {
    top = await root.getDirectoryHandle(ROOT_NAME);
    const server = await top.getDirectoryHandle(await nameOf(key.server));
    await removeIfThere(server, await nameOf(key.user));
  } catch (e) {
    if (!isNotFound(e)) throw e;
  }
}

async function chunksDir(dbDir: DirH, create: boolean): Promise<DirH | null> {
  try {
    return await dbDir.getDirectoryHandle("chunks", { create });
  } catch (e) {
    if (!create && isNotFound(e)) return null;
    throw e;
  }
}

/** Bytes the Chunks of a Database take. Zero-length files are left-overs, not Chunks. */
export async function storedBytes(root: DirH, key: StoreKey, database: string): Promise<number> {
  const db = await databaseDir(root, key, database, false);
  const dir = db && (await chunksDir(db, false));
  if (!dir) return 0;
  let total = 0;
  for await (const [, entry] of dir.entries()) {
    if (entry.kind !== "file") continue;
    try {
      total += (await entry.getFile()).size;
    } catch {
      // A file another tab is writing right now: it is not counted until its sync is done.
    }
  }
  return total;
}

const STATE_PREFIX = "state.";

/** Whether the directory holds any state file, whole or not. */
export async function hasStateFiles(dbDir: DirH): Promise<boolean> {
  for await (const [name] of dbDir.entries()) if (name.startsWith(STATE_PREFIX)) return true;
  return false;
}

/**
 * The newest saved state that is whole. A state is written to a new file
 * (`state.<seq>`) and the older ones are removed only afterwards, so a tab
 * killed while writing leaves a file that is a prefix of the new JSON (which
 * does not parse) next to the intact previous one, never a mixture of both.
 */
export async function readState(dbDir: DirH): Promise<{ text: string; seq: number } | null> {
  const seqs: number[] = [];
  for await (const [name] of dbDir.entries()) {
    if (name.startsWith(STATE_PREFIX)) {
      const seq = Number(name.slice(STATE_PREFIX.length));
      if (Number.isSafeInteger(seq)) seqs.push(seq);
    }
  }
  seqs.sort((a, b) => b - a);
  for (const seq of seqs) {
    const file = await dbDir.getFileHandle(STATE_PREFIX + seq);
    const handle = await file.createSyncAccessHandle();
    let text: string;
    try {
      const bytes = new Uint8Array(handle.getSize());
      readFully(handle, bytes);
      text = new TextDecoder().decode(bytes);
    } finally {
      handle.close();
    }
    if (isWholeState(text)) return { text, seq };
  }
  return null;
}

/** Whether `text` is a complete state (JSON that parses and has the fields every writer gives it). */
export function isWholeState(text: string): boolean {
  try {
    const v = JSON.parse(text) as { format?: unknown; chunk_list?: unknown; last_synced?: unknown };
    return typeof v === "object" && v !== null && typeof v.format === "number" && typeof v.last_synced === "number" && typeof v.chunk_list === "object";
  } catch {
    return false;
  }
}

/** Writes a state as a new file, then removes the older ones. */
export async function writeState(dbDir: DirH, text: string): Promise<void> {
  const old: string[] = [];
  let next = 1;
  for await (const [name] of dbDir.entries()) {
    if (!name.startsWith(STATE_PREFIX)) continue;
    const seq = Number(name.slice(STATE_PREFIX.length));
    if (Number.isSafeInteger(seq)) {
      old.push(name);
      next = Math.max(next, seq + 1);
    }
  }
  const file = await dbDir.getFileHandle(STATE_PREFIX + next, { create: true });
  const handle = await file.createSyncAccessHandle();
  try {
    writeFully(handle, new TextEncoder().encode(text));
    handle.flush();
  } finally {
    handle.close();
  }
  for (const name of old) await removeIfThere(dbDir, name);
}

function readFully(handle: SyncAccess, into: Uint8Array): void {
  let done = 0;
  while (done < into.length) {
    const n = handle.read(into.subarray(done), { at: done });
    if (n <= 0) break;
    done += n;
  }
}

function writeFully(handle: SyncAccess, bytes: Uint8Array): void {
  handle.truncate(0);
  let done = 0;
  while (done < bytes.length) {
    const n = handle.write(bytes.subarray(done), { at: done });
    if (n <= 0) throw new Error("the file system took no more bytes");
    done += n;
  }
}

/**
 * The Chunk store the wasm sync engine calls, synchronously, over OPFS sync
 * access handles. `has` and `list` answer from a snapshot read when the store
 * is opened; bytes are read and written through handles opened beforehand with
 * `prepare`. Removing a file is asynchronous in OPFS, so `remove` empties it
 * (a zero-length file is never a Chunk) and `close` removes it.
 *
 * Handles are exclusive across tabs: the caller holds the Database's lock for
 * as long as the store is open.
 */
export class ChunkBackend {
  private handles = new Map<string, SyncAccess>();
  private emptied = new Set<string>();
  /** The error the last failed write threw, so the caller can tell a full disk from the engine's own wording. */
  failure: unknown = null;

  private constructor(
    private dir: DirH,
    private sizes: Map<string, number>,
    private modified: Map<string, number>,
  ) {}

  static async open(db: DirH, create: boolean): Promise<ChunkBackend> {
    const dir = await chunksDir(db, create);
    const sizes = new Map<string, number>();
    const modified = new Map<string, number>();
    if (dir) {
      for await (const [name, entry] of dir.entries()) {
        if (entry.kind !== "file") continue;
        const file = await entry.getFile();
        sizes.set(name, file.size);
        modified.set(name, file.lastModified);
      }
    }
    return new ChunkBackend(dir ?? (undefined as unknown as DirH), sizes, modified);
  }

  /**
   * Opens handles for `hashes` (creating files when `create`); files that do
   * not exist are skipped. When one cannot be opened, the ones opened for this
   * call are closed again before the error is thrown. Files created here are
   * recorded as empty, so `close` removes them unless they were filled.
   */
  async prepare(hashes: string[], create: boolean): Promise<void> {
    const todo = hashes.filter((h) => !this.handles.has(h) && (create || (this.sizes.get(h) ?? 0) > 0));
    for (let i = 0; i < todo.length; i += 32) {
      const batch = todo.slice(i, i + 32);
      const results = await Promise.allSettled(
        batch.map(async (hash) => {
          const existed = this.sizes.has(hash);
          const file = await this.dir.getFileHandle(hash, { create });
          if (!existed) this.sizes.set(hash, 0);
          return [hash, await file.createSyncAccessHandle()] as const;
        }),
      );
      let failure: PromiseRejectedResult | undefined;
      for (const r of results) {
        if (r.status === "fulfilled") this.handles.set(r.value[0], r.value[1]);
        else failure ??= r;
      }
      if (failure) {
        for (const [hash] of results.flatMap((r) => (r.status === "fulfilled" ? [r.value] : []))) this.release(hash);
        throw failure.reason;
      }
    }
  }

  /** Closes the handle of a Chunk that was written (the bytes stay stored). */
  release(hash: string): void {
    const handle = this.handles.get(hash);
    if (handle) {
      handle.close();
      this.handles.delete(hash);
    }
  }

  has(hash: string): boolean {
    return (this.sizes.get(hash) ?? 0) > 0;
  }

  get(hash: string): Uint8Array | undefined {
    if (!this.has(hash)) return undefined;
    const handle = this.handles.get(hash);
    if (!handle) throw new Error(`Chunk ${hash} was not prepared for reading`);
    const bytes = new Uint8Array(handle.getSize());
    readFully(handle, bytes);
    return bytes;
  }

  put(hash: string, bytes: Uint8Array): void {
    const handle = this.handles.get(hash);
    if (!handle) throw new Error(`Chunk ${hash} was not prepared for writing`);
    try {
      writeFully(handle, bytes);
      handle.flush();
    } catch (e) {
      this.failure = e;
      throw e;
    }
    this.sizes.set(hash, bytes.length);
    this.emptied.delete(hash);
  }

  remove(hash: string): void {
    const handle = this.handles.get(hash);
    if (handle) {
      handle.truncate(0);
      handle.flush();
    }
    this.sizes.set(hash, 0);
    this.emptied.add(hash);
  }

  list(): string {
    return JSON.stringify([...this.sizes].filter(([, size]) => size > 0).map(([hash]) => hash));
  }

  listIdle(secs: number): string {
    const cutoff = Date.now() - secs * 1000;
    return JSON.stringify(
      [...this.sizes].filter(([hash, size]) => size > 0 && (this.modified.get(hash) ?? 0) <= cutoff).map(([hash]) => hash),
    );
  }

  /** Closes every handle and removes the files that were emptied or never filled. */
  async close(): Promise<void> {
    for (const handle of this.handles.values()) {
      try {
        handle.close();
      } catch {
        // already closed
      }
    }
    this.handles.clear();
    if (!this.dir) return;
    const gone = new Set(this.emptied);
    for (const [hash, size] of this.sizes) if (size === 0) gone.add(hash);
    for (const hash of gone) {
      try {
        await this.dir.removeEntry(hash);
      } catch (e) {
        if (!isNotFound(e)) throw e;
      }
    }
  }
}
