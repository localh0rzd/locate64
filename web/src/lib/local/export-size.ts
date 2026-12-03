import { apiUrl } from "../base";

/**
 * The Export size of a Database in bytes, for the confirmation: from the Databases list, or, when the Server has not built
 * that Export yet (the list gives the size only once it has), from the Export's own Chunk list, which the sync would ask for
 * anyway. Null when the Server cannot say (unreachable, refused, not listed).
 */
export async function fetchExportSize(fetcher: typeof fetch, base: string, database: string): Promise<number | null> {
  const get = async (path: string): Promise<unknown> => {
    const response = await fetcher(apiUrl(base, path), { credentials: "same-origin", cache: "no-store" });
    return response.ok ? ((await response.json()) as unknown) : null;
  };
  const sizeOf = (value: unknown): number | null => {
    const size = (value as { export_size?: unknown } | null)?.export_size;
    return typeof size === "number" && Number.isFinite(size) && size >= 0 ? size : null;
  };
  try {
    const list = await get("api/v1/databases");
    if (!Array.isArray(list)) return null;
    const entry = list.find((d: { name?: unknown }) => d?.name === database);
    if (entry === undefined) return null;
    return sizeOf(entry) ?? sizeOf(await get(`api/v1/databases/${encodeURIComponent(database)}/export`));
  } catch {
    return null;
  }
}

/**
 * Who the Server says is signed in right now: the username, null for the Guest. Rejects when it cannot say (unreachable,
 * not signed in, an answer without a name), so that whoever deletes data on this basis deletes nothing then.
 */
export async function fetchCurrentUser(fetcher: typeof fetch, base: string): Promise<string | null> {
  const response = await fetcher(apiUrl(base, "api/v1/user"), { credentials: "same-origin", cache: "no-store" });
  if (!response.ok) throw new Error(`user: ${response.status}`);
  const who = (await response.json()) as { username?: unknown; guest?: unknown };
  if (who.guest === true) return null;
  if (typeof who.username !== "string") throw new Error("user: no name");
  return who.username;
}
