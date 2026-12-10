/** Percent-encodes like core's `percent_encode_component`: only `A-Za-z0-9-._~` stay as they are. */
export function percentEncode(text: string): string {
  let out = "";
  for (const byte of new TextEncoder().encode(text)) {
    const c = String.fromCharCode(byte);
    out += /[A-Za-z0-9\-._~]/.test(c) ? c : `%${byte.toString(16).toUpperCase().padStart(2, "0")}`;
  }
  return out;
}

/**
 * The Hit link of a Hit (the link core's `HitLink::parse` reads back): `<origin>/open?db=<Database>&path=<Published path>`, both
 * percent-encoded. `origin` is the Public URL, or the browser's address with the base path.
 */
export function hitLink(origin: string, database: string, publishedPath: string): string {
  return `${origin.replace(/\/+$/, "")}/open?db=${percentEncode(database)}&path=${percentEncode(publishedPath)}`;
}
