/// <reference lib="webworker" />
// The dedicated Worker: the wasm sync engine, the OPFS Chunk store and the
// Synced indexes live here, off the page's thread. The page talks to it only
// through `LocalClient` (protocol.ts).
import init, * as wasm from "../wasm/locate64_wasm.js";
import { processLocks, webLocks } from "./locks";
import { handle, type WorkerMessage, type WorkerRequest } from "./protocol";
import { SyncService } from "./service";
import type { DirH } from "./opfs";
import { probeStorage } from "./probe";
import { CHANNEL_NAME } from "./wipe";

const scope = self as unknown as DedicatedWorkerGlobalScope;
const post = (m: WorkerMessage) => scope.postMessage(m);

async function start(): Promise<void> {
  if (!navigator.storage?.getDirectory) {
    post({ type: "unavailable", reason: "no-opfs" });
    return;
  }
  let root: DirH;
  try {
    root = (await navigator.storage.getDirectory()) as unknown as DirH;
    // Private windows and some browsers refuse sync access handles; find out now, not mid-sync.
    await probeStorage(root, Date.now());
  } catch {
    post({ type: "unavailable", reason: "opfs-refused" });
    return;
  }
  try {
    await init();
  } catch {
    post({ type: "unavailable", reason: "wasm-failed" });
    return;
  }
  const channel = typeof BroadcastChannel === "function" ? new BroadcastChannel(CHANNEL_NAME) : null;
  const service = new SyncService({
    api: {
      engine: new wasm.SyncEngine() as never,
      readListReply: wasm.readListReply,
      readChunkReplyKind: wasm.readChunkReplyKind,
      exportPath: wasm.exportPath,
      chunkPath: wasm.chunkPath,
      liveHashes: wasm.liveHashes,
      refreshedState: wasm.refreshedState,
      collectGarbage: wasm.collectGarbage,
      localHitLimit: wasm.localHitLimit,
      gcGraceSecs: () => wasm.gcGraceSecs(),
      repairRounds: () => wasm.repairRounds(),
      stateFormat: () => wasm.stateFormat(),
    },
    root,
    locks: navigator.locks ? webLocks(navigator.locks as never) : processLocks(),
    fetch: (input, init) => fetch(input, init),
    now: () => Date.now(),
    busy: (database, busy) => post({ type: busy ? "busy" : "free", database }),
    ...(channel
      ? {
          channel: {
            post: (m) => channel.postMessage(m),
            onMessage: (listener) => {
              channel.onmessage = (e) => listener(e.data);
            },
          },
        }
      : {}),
  });
  const running = new Map<number, AbortController>();
  scope.onmessage = (e: MessageEvent<WorkerRequest>) => void handle(service, e.data, post, running);
  post({ type: "ready" });
}

void start();
