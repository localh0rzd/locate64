import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { DirH, FileH, SyncAccess } from "../src/lib/local/opfs";
import type { EngineApi, SessionLike } from "../src/lib/local/service";

// The status mapping and the limits are the core's, not re-stated here: the real wasm module answers them
// (needs `npm run wasm`, as the other model tests do).
const wasmFile = join(process.cwd(), "src/lib/wasm/locate64_wasm_bg.wasm");
const real: any = existsSync(wasmFile) ? await import("../src/lib/wasm/locate64_wasm.js") : null;
if (real) real.initSync({ module: readFileSync(wasmFile) });

export class DomError extends Error {
  constructor(name: string) {
    super(name);
    this.name = name;
  }
}

/** What every directory of one fake file system shares: its clock and the faults tests inject. */
export interface FakeEnv {
  clock: () => number;
  /** Runs after every write to a file; may throw (a full disk). */
  onWrite: (file: FakeFile) => void;
  /** File name prefixes whose sync access handle cannot be opened. */
  openFails: Set<string>;
}

export class FakeFile implements FileH {
  kind = "file" as const;
  data = new Uint8Array(0);
  modified = 0;
  handleOpen = false;
  constructor(
    public name: string,
    readonly env: FakeEnv,
  ) {}
  get clock() {
    return this.env.clock;
  }
  private get onWrite() {
    return this.env.onWrite;
  }
  async getFile() {
    return { size: this.data.length, lastModified: this.modified };
  }
  async createSyncAccessHandle(): Promise<SyncAccess> {
    if (this.handleOpen || [...this.env.openFails].some((prefix) => this.name.startsWith(prefix))) throw new DomError("NoModificationAllowedError");
    this.handleOpen = true;
    const file = this;
    return {
      read(buffer, options) {
        const at = options?.at ?? 0;
        const n = Math.max(0, Math.min(buffer.length, file.data.length - at));
        buffer.set(file.data.subarray(at, at + n));
        return n;
      },
      write(buffer, options) {
        const at = options?.at ?? 0;
        if (at + buffer.length > file.data.length) {
          const grown = new Uint8Array(at + buffer.length);
          grown.set(file.data);
          file.data = grown;
        }
        file.data.set(buffer, at);
        file.modified = file.clock();
        file.onWrite(file);
        return buffer.length;
      },
      truncate(size) {
        file.data = file.data.slice(0, size);
      },
      getSize: () => file.data.length,
      flush() {},
      close() {
        file.handleOpen = false;
      },
    };
  }
}

export class FakeDir implements DirH {
  kind = "directory" as const;
  children = new Map<string, FakeDir | FakeFile>();
  constructor(
    public name = "",
    readonly env: FakeEnv = { clock: () => 0, onWrite: () => {}, openFails: new Set() },
  ) {}
  async getDirectoryHandle(name: string, options?: { create?: boolean }): Promise<DirH> {
    const found = this.children.get(name);
    if (found?.kind === "directory") return found;
    if (found) throw new DomError("TypeMismatchError");
    if (!options?.create) throw new DomError("NotFoundError");
    const dir = new FakeDir(name, this.env);
    this.children.set(name, dir);
    return dir;
  }
  async getFileHandle(name: string, options?: { create?: boolean }): Promise<FileH> {
    const found = this.children.get(name);
    if (found?.kind === "file") return found;
    if (found) throw new DomError("TypeMismatchError");
    if (!options?.create) throw new DomError("NotFoundError");
    const file = new FakeFile(name, this.env);
    file.modified = this.env.clock();
    this.children.set(name, file);
    return file;
  }
  async removeEntry(name: string, options?: { recursive?: boolean }): Promise<void> {
    const found = this.children.get(name);
    if (!found) throw new DomError("NotFoundError");
    if (found.kind === "file" && found.handleOpen) throw new DomError("NoModificationAllowedError");
    if (found.kind === "directory" && found.children.size > 0 && !options?.recursive) throw new DomError("InvalidModificationError");
    if (found.kind === "directory" && hasOpenHandle(found)) throw new DomError("NoModificationAllowedError");
    this.children.delete(name);
  }
  async *entries(): AsyncIterable<[string, DirH | FileH]> {
    for (const entry of [...this.children]) yield entry;
  }
}

function hasOpenHandle(dir: FakeDir): boolean {
  for (const c of dir.children.values()) {
    if (c.kind === "file" ? c.handleOpen : hasOpenHandle(c)) return true;
  }
  return false;
}

/** Every file path (relative) below a directory, with its size. */
export function tree(dir: FakeDir, prefix = ""): string[] {
  const out: string[] = [];
  for (const [name, child] of dir.children) {
    if (child.kind === "directory") out.push(...tree(child, `${prefix}${name}/`));
    else out.push(`${prefix}${name}`);
  }
  return out.sort();
}

export function anyOpenHandle(dir: FakeDir): boolean {
  return hasOpenHandle(dir);
}

export function newRoot(clock: () => number = () => 0, faults: Partial<Pick<FakeEnv, "onWrite">> = {}): FakeDir {
  return new FakeDir("", { clock, onWrite: faults.onWrite ?? (() => {}), openFails: new Set() });
}

/** Finds a file or directory below a fake root by its slash path. */
export function nodeAt(root: FakeDir, path: string): FakeDir | FakeFile {
  let node: FakeDir | FakeFile = root;
  for (const part of path.split("/")) {
    if (node.kind !== "directory") throw new Error(`no ${path}`);
    const next: FakeDir | FakeFile | undefined = node.children.get(part);
    if (!next) throw new Error(`no ${path}`);
    node = next;
  }
  return node;
}

/** The text a fake Chunk has: valid exactly when it is `chunk:<name>`. */
export const chunkBytes = (name: string) => new TextEncoder().encode(`chunk:${name}`);

/** An `index_version` above 2^53: JavaScript's `JSON.parse` then `stringify` turns it into 3145560900900142000. */
export const INDEX_VERSION = "3145560900900142112";

const storeError = () => new Error(JSON.stringify({ kind: "store", message: { id: "sync-error-store" } }));

/**
 * A stand-in for the wasm engine with the same contract: a Chunk list is
 * `{"main": [names...]}`; a Chunk is whole when its bytes are `chunk:<name>`;
 * a Synced index "contains" the names of its Chunks (a search hit per name
 * that contains the query). Like the core it gives up on a Chunk after three
 * rejected bodies, and like the wasm build it turns a failing store call into
 * a `store` error. What a Server's status means, and the limits, are the real
 * core's (through the wasm module).
 */
export function fakeApi(): EngineApi & { sessions: number; searches: string[] } {
  const slots = new Map<string, string[]>();
  const api = {
    sessions: 0,
    searches: [] as string[],
    engine: {
      begin(slot: string, _url: string, _db: string, listJson: string, etag: string | null | undefined, _folded: boolean, backend: any): SessionLike {
        api.sessions++;
        const list = (JSON.parse(listJson) as { main: string[] }).main;
        // Kept as text: the core's state holds the list as the Server sent it, a 64-bit version exact.
        const listText = listJson;
        const have = (n: string) => backend.has(n);
        const done = { fetched: 0 };
        const rejected = new Map<string, number>();
        return {
          planned: () => JSON.stringify({ needed_chunks: list.filter((n) => !have(n)).length, percent: 0 }),
          live: () => [...list],
          missing: () => list.filter((n) => !have(n)),
          accept(hex: string, bytes: Uint8Array) {
            if (new TextDecoder().decode(bytes) !== `chunk:${hex}`) {
              const times = (rejected.get(hex) ?? 0) + 1;
              rejected.set(hex, times);
              if (times >= 3) throw new Error(JSON.stringify({ kind: "corrupt-chunk", message: { id: "sync-error-corrupt-chunk" } }));
              return JSON.stringify({ result: "rejected" });
            }
            try {
              backend.put(hex, bytes);
            } catch {
              throw storeError();
            }
            done.fetched++;
            return JSON.stringify({ result: "stored", bytes: bytes.length, percent: Math.round((done.fetched * 100) / list.length) });
          },
          finish(now: number) {
            const bad = list.filter((n) => {
              const got = backend.get(n);
              return !got || new TextDecoder().decode(got) !== `chunk:${n}`;
            });
            if (bad.length > 0) {
              for (const n of bad) backend.remove(n);
              return JSON.stringify({ result: "repair", hashes: bad, bytes: 1, percent: 10 });
            }
            slots.set(slot, list);
            return JSON.stringify({
              result: "swapped",
              state: `{"format":1,"etag":${JSON.stringify(etag ?? null)},"last_synced":${now},"folded_names":false,"chunk_list":${listText}}`,
            });
          },
        };
      },
      restore(slot: string, _url: string, _db: string, stateJson: string, backend: any) {
        const state = JSON.parse(stateJson) as { format: number; chunk_list: { main: string[] }; last_synced: number };
        if (state.format !== real.stateFormat()) return JSON.stringify({ status: "damaged" });
        const list = state.chunk_list.main;
        // The core checks the list against its Chunks, its version included: a rounded one does not match.
        if (!stateJson.includes(`"index_version":${INDEX_VERSION}`)) return JSON.stringify({ status: "damaged" });
        for (const n of list) {
          const got = backend.has(n) ? backend.get(n) : null;
          if (!got) return JSON.stringify({ status: "evicted" });
          if (new TextDecoder().decode(got) !== `chunk:${n}`) return JSON.stringify({ status: "damaged" });
        }
        slots.set(slot, list);
        return JSON.stringify({ status: "restored", last_synced: state.last_synced });
      },
      forget: (slot: string) => void slots.delete(slot),
      forgetPrefix(prefix: string) {
        for (const s of [...slots.keys()]) if (s.startsWith(prefix)) slots.delete(s);
      },
      isLoaded: (slot: string) => slots.has(slot),
      search(slot: string, query: string) {
        api.searches.push(slot);
        const list = slots.get(slot);
        if (!list) throw new Error(JSON.stringify({ kind: "no-index", message: { id: "sync-error-source" } }));
        return JSON.stringify({ hits: list.filter((n) => n.includes(query)).map((n) => ({ path: `/${n}` })), capped: false });
      },
    },
    // a fresh list is the fake's JSON; every other status is the core's
    readListReply(status: number, etag: string | null | undefined, body: Uint8Array) {
      if (status === 200) return JSON.stringify({ result: "fresh", list: new TextDecoder().decode(body), etag: etag ?? null });
      return real.readListReply(status, etag, body);
    },
    readChunkReplyKind: (status: number) => real.readChunkReplyKind(status),
    exportPath: (db: string) => `/api/v1/databases/${db}/export`,
    chunkPath: (hex: string) => `/api/v1/chunks/${hex}`,
    refreshedState: (stateJson: string, lastSynced: number) => stateJson.replace(/"last_synced":\d+/, `"last_synced":${lastSynced}`),
    liveHashes(stateJson: string) {
      return (JSON.parse(stateJson) as { chunk_list: { main: string[] } }).chunk_list.main;
    },
    collectGarbage(backend: any, live: string[], grace: number) {
      let n = 0;
      const idle = JSON.parse(backend.listIdle(grace)) as string[];
      for (const h of idle) if (!live.includes(h)) (backend.remove(h), n++);
      return n;
    },
    localHitLimit: () => 1000,
    gcGraceSecs: () => real.gcGraceSecs(),
    repairRounds: () => real.repairRounds(),
    stateFormat: () => real.stateFormat(),
  };
  return api as unknown as EngineApi & { sessions: number; searches: string[] };
}

export interface FakeServer {
  fetch: typeof fetch;
  requests: { url: string; headers: Record<string, string>; cache: RequestCache | undefined }[];
  /** The Chunks the list names; replace to publish a new version. */
  list: string[];
  etag: string;
  /** Who `GET api/v1/user` says is signed in (null: nobody, a 401). */
  user: string | null;
  /** A hook run before each Chunk answer; return a promise to hold it. */
  gate: ((url: string) => Promise<void>) | null;
  /** Status to answer every request with, instead of the content. */
  forceStatus: number | null;
  /** Status to answer the Chunk list request with (not the Chunks). */
  listStatus: number | null;
  /** Status to answer every Chunk request with. */
  chunkStatus: number | null;
  /** Names answered with wrong bytes (once). */
  corrupt: Set<string>;
  /** Names always answered with wrong bytes. */
  alwaysCorrupt: Set<string>;
}

export function fakeServer(list: string[], user: string | null = "alice"): FakeServer {
  const server: FakeServer = {
    requests: [],
    list,
    etag: '"v1"',
    user,
    gate: null,
    forceStatus: null,
    listStatus: null,
    chunkStatus: null,
    corrupt: new Set(),
    alwaysCorrupt: new Set(),
    fetch: (async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const headers = (init?.headers ?? {}) as Record<string, string>;
      server.requests.push({ url, headers, cache: init?.cache });
      if (server.gate) await server.gate(url);
      if (init?.signal?.aborted) throw new DomError("AbortError");
      if (server.forceStatus !== null) return new Response("", { status: server.forceStatus });
      if (url.endsWith("/api/v1/user")) {
        if (server.user === null) return new Response("", { status: 401 });
        if (server.user === "guest") return new Response(JSON.stringify({ guest: true }), { status: 200 });
        return new Response(JSON.stringify({ username: server.user }), { status: 200 });
      }
      if (url.includes("/export")) {
        if (server.listStatus !== null) return new Response("", { status: server.listStatus });
        if (headers["If-None-Match"] === server.etag) return new Response(null, { status: 304 });
        return new Response(`{"main":${JSON.stringify(server.list)},"index_version":${INDEX_VERSION}}`, { status: 200, headers: { ETag: server.etag } });
      }
      if (server.chunkStatus !== null) return new Response("", { status: server.chunkStatus });
      const name = url.split("/chunks/")[1]!;
      if (server.alwaysCorrupt.has(name) || server.corrupt.delete(name)) return new Response("garbage", { status: 200 });
      return new Response(chunkBytes(name), { status: 200 });
    }) as typeof fetch,
  };
  return server;
}
