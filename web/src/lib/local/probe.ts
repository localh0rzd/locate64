import type { DirH } from "./opfs";

const PREFIX = ".probe-";
/** A probe file older than this belongs to a Worker that died; a younger one may be in use right now. */
const STALE_MS = 60_000;

/**
 * Finds out now, not mid-sync, whether this browser gives out OPFS sync access
 * handles (private windows and some browsers refuse them). Each Worker uses a
 * name of its own, so Workers starting together do not collide, and removes its
 * file whatever happens. Rejects when the handle cannot be opened.
 */
export async function probeStorage(root: DirH, now: number): Promise<void> {
  const name = `${PREFIX}${crypto.randomUUID()}`;
  try {
    const file = await root.getFileHandle(name, { create: true });
    const handle = await (file as unknown as { createSyncAccessHandle(): Promise<{ close(): void }> }).createSyncAccessHandle();
    handle.close();
  } finally {
    await root.removeEntry(name).catch(() => {});
    await removeStale(root, name, now);
  }
}

async function removeStale(root: DirH, own: string, now: number): Promise<void> {
  try {
    for await (const [name, entry] of root.entries()) {
      if (name === own || !name.startsWith(PREFIX) || entry.kind !== "file") continue;
      try {
        const file = await entry.getFile();
        if (now - file.lastModified >= STALE_MS) await root.removeEntry(name);
      } catch {
        // someone else's file: it may be in use or already gone
      }
    }
  } catch {
    // listing is best effort
  }
}
