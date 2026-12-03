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

/**
 * The Export sizes the Databases list gives, by Database name, from one request. A Database whose Export the Server has not
 * built yet has none: the Settings list shows it as unknown and must not make the Server build it. Rejects when the list
 * cannot be read.
 */
export async function fetchExportSizes(fetcher: typeof fetch, base: string): Promise<Map<string, number>> {
  const response = await fetcher(apiUrl(base, "api/v1/databases"), { credentials: "same-origin", cache: "no-store" });
  if (!response.ok) throw new Error(`databases: ${response.status}`);
  const list = (await response.json()) as unknown;
  const sizes = new Map<string, number>();
  if (!Array.isArray(list)) return sizes;
  for (const d of list as { name?: unknown; export_size?: unknown }[]) {
    if (typeof d?.name === "string" && typeof d.export_size === "number" && Number.isFinite(d.export_size) && d.export_size >= 0) sizes.set(d.name, d.export_size);
  }
  return sizes;
}
