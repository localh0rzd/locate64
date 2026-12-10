/**
 * Where the app is served from. index.html carries `<base href>` (the Server
 * writes the base path into it), so `document.baseURI` is the base: every API
 * call and link is resolved against it, never against the page's own path.
 */
export function baseUrl(doc: { baseURI: string } = document): string {
  const url = new URL(doc.baseURI);
  url.search = "";
  url.hash = "";
  if (!url.pathname.endsWith("/")) url.pathname += "/";
  return url.toString();
}

/** `path` (no leading slash) below the base. */
export function apiUrl(base: string, path: string): string {
  return new URL(path, base).toString();
}

/** The Server's own URL for the model's Source `server` field and the origin of Hit links when no Public URL is set: origin plus base path, no trailing slash. */
export function serverKey(base: string): string {
  return base.replace(/\/+$/, "");
}

/** The client route (the path below the base, no slashes at the ends). */
export function routeOf(base: string, location: { pathname: string }): string {
  const basePath = new URL(base).pathname;
  const path = location.pathname.startsWith(basePath)
    ? location.pathname.slice(basePath.length)
    : location.pathname.replace(/^\/+/, "");
  return path.replace(/^\/+|\/+$/g, "");
}

/** Below the base: a Database's content endpoint (`kind` is `content`, `preview` or `thumbnail`) for a Published path. */
export function databasePath(source: string, kind: "content" | "preview" | "thumbnail", publishedPath: string, extra = ""): string {
  return `api/v1/databases/${encodeURIComponent(source)}/${kind}?path=${encodeURIComponent(publishedPath)}${extra}`;
}
