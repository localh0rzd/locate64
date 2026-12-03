import { serverKey } from "../base";
import type { ModelEvent } from "../types";
import { LocalClient, type WorkerLike } from "./client";
import { SearchLocallyStore } from "./enabled";
import { fetchCurrentUser, fetchExportSize, fetchExportSizes } from "./export-size";
import { LocalSearch } from "./controller";
import { processLocks, webLocks } from "./locks";
import type { DirH, StoreKey } from "./opfs";
import { CHANNEL_NAME, discardData, wipeUserData } from "./wipe";

/** The one Worker of this page (made on first use, so a page that never searches locally never starts it). */
let client: LocalClient | null = null;

function sharedClient(): LocalClient {
  // A real Worker has the members `WorkerLike` uses (the handlers only read `data`).
  client ??= new LocalClient(() => new Worker(new URL("./worker.ts", import.meta.url), { type: "module" }) as unknown as WorkerLike);
  return client;
}

/** What deleting from the page needs: the file system, the locks, and the channel that tells the Workers. */
async function pageDeps(storage: Pick<StorageManager, "getDirectory"> | undefined) {
  if (!storage?.getDirectory) return null;
  let root: DirH;
  try {
    root = (await storage.getDirectory()) as unknown as DirH;
  } catch {
    // The browser gives this page no file system, so nothing was stored by it.
    return null;
  }
  const channel = typeof BroadcastChannel === "function" ? new BroadcastChannel(CHANNEL_NAME) : null;
  return {
    root,
    locks: navigator.locks ? webLocks(navigator.locks as never) : processLocks(),
    now: () => Date.now(),
    channel,
  };
}

/** Deletes a User's data from the page itself: signing out must not have to start the wasm module to delete files. */
export async function wipeDirect(key: StoreKey, storage: Pick<StorageManager, "getDirectory"> | undefined = navigator.storage): Promise<void> {
  const deps = await pageDeps(storage);
  if (!deps) return;
  try {
    await wipeUserData(
      { ...deps, announce: (k, removedAt) => deps.channel?.postMessage({ server: k.server, user: k.user, ...(removedAt !== undefined ? { removedAt } : {}) }) },
      key,
    );
  } finally {
    deps.channel?.close();
  }
}

/** Deletes one Database's data from the page itself (the Worker could not), under its locks, telling the Workers. */
export async function discardDirect(key: StoreKey, database: string, storage: Pick<StorageManager, "getDirectory"> | undefined = navigator.storage): Promise<void> {
  const deps = await pageDeps(storage);
  if (!deps) return;
  try {
    await discardData(
      {
        ...deps,
        announce: (k, db, removedAt) =>
          deps.channel?.postMessage({ server: k.server, user: k.user, ...(db !== undefined ? { database: db } : {}), ...(removedAt !== undefined ? { removedAt } : {}) }),
      },
      key,
      database,
    );
  } finally {
    deps.channel?.close();
  }
}

/**
 * The local search of one signed-in User of this page, for `HostDeps.local`.
 * The Guest has no User id, so nothing is keyed for them: they get none.
 */
export function localFor(base: string, username: string | null, timeZone: string | null, fetcher: typeof fetch = (...args) => fetch(...args)) {
  if (username === null) return undefined;
  const key: StoreKey = { server: serverKey(base), user: username };
  return (send: (event: ModelEvent) => void) =>
    new LocalSearch({
      client: sharedClient(),
      wipeDirect,
      discardDirect,
      key,
      base,
      send,
      now: () => Date.now(),
      timeZone,
      onWipe: (listener) => {
        if (typeof BroadcastChannel !== "function") return () => {};
        const channel = new BroadcastChannel(CHANNEL_NAME);
        channel.onmessage = (e) => listener(e.data);
        return () => channel.close();
      },
      currentUser: () => fetchCurrentUser(fetcher, base),
      exportSize: (database) => fetchExportSize(fetcher, base, database),
      exportSizes: () => fetchExportSizes(fetcher, base),
      enabled: new SearchLocallyStore(localStorage, key),
      ...(navigator.storage?.estimate ? { estimate: () => navigator.storage.estimate() } : {}),
      ...(navigator.storage?.persist ? { persist: () => navigator.storage.persist() } : {}),
    });
}
