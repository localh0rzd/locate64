/** Percent-encodes like core's `percent_encode_component`: only `A-Za-z0-9-._~` stay as they are. */
export function percentEncode(text: string): string {
  let out = "";
  for (const byte of new TextEncoder().encode(text)) {
    const c = String.fromCharCode(byte);
    out += /[A-Za-z0-9\-._~]/.test(c) ? c : `%${byte.toString(16).toUpperCase().padStart(2, "0")}`;
  }
  return out;
}

/** The `locate64://open` link of a Hit (`Link` in core's link.rs). */
export function locateLink(server: string, database: string, publishedPath: string): string {
  return `locate64://open?server=${percentEncode(server)}&db=${percentEncode(database)}&path=${percentEncode(publishedPath)}`;
}
