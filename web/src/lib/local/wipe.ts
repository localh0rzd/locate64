import type { Locks } from "./locks";
import { type DirH, type StoreKey, nameOf, removeDatabase, removeUser } from "./opfs";

/** The name of the Web Lock a User's data is under: shared by syncs and loads, exclusive for the wipe. */
export async function userLockName(key: StoreKey): Promise<string> {
  const [server, user] = await Promise.all([nameOf(key.server), nameOf(key.user)]);
  return `locate64-user:${server}:${user}`;
}

export const CHANNEL_NAME = "locate64-sync";

/** The Web Lock one Database's files are under (exclusive while they are written or removed). */
export async function databaseLockName(key: StoreKey, database: string): Promise<string> {
  return `${await userLockName(key)}:${await nameOf(database)}`;
}

/**
 * Tells the other Workers of the origin that data is gone. `database` absent:
 * all of the User's. Without `removedAt` it stops what they are running and
 * drops what they loaded; with it (sent after the removal, inside the lock) it
 * only drops what they loaded before that moment, so a sync that started after
 * the lock was released is not hit by a late message.
 */
export type Announce = (key: StoreKey, database: string | undefined, removedAt?: number) => void;

interface DeleteDeps {
  root: DirH;
  locks: Locks;
  /** Milliseconds since the Unix epoch. */
  now: () => number;
}

/**
 * Deletes everything a User has stored for a Server. It first tells every
 * Worker of the origin (which stops their running syncs and drops their loaded
 * indexes, so they let go of the files), then takes the User's lock alone and
 * removes the directory, and tells them again before it lets the lock go: a
 * load that got in between the first message and the lock holds the lock until
 * it is done, so it can only be dropped by that second message. A removal
 * waits for the browser to close the access handles of an ended Worker
 * (`removeEntry` fails while one is open, which can outlast the Worker's locks
 * by a moment). Nothing can be re-created afterwards by a sync that was
 * running: it holds its share of the lock until it has stopped, and a new one
 * needs the Server to answer first.
 *
 * The page calls this directly when no Worker was ever started or the Worker
 * is stuck, so signing out never has to load the wasm module to delete files.
 */
export async function wipeUserData(deps: DeleteDeps & { announce(key: StoreKey, removedAt?: number): void }, key: StoreKey): Promise<void> {
  deps.announce(key);
  await deps.locks.request(await userLockName(key), "exclusive", undefined, async () => {
    await removeUser(deps.root, key);
    deps.announce(key, deps.now());
  });
}

/** The same for one Database: under the User's shared lock and the Database's exclusive one. */
export async function discardData(deps: DeleteDeps & { announce: Announce }, key: StoreKey, database: string): Promise<void> {
  deps.announce(key, database);
  await deps.locks.request(await userLockName(key), "shared", undefined, async () =>
    deps.locks.request(await databaseLockName(key, database), "exclusive", undefined, async () => {
      await removeDatabase(deps.root, key, database);
      deps.announce(key, database, deps.now());
    }),
  );
}
