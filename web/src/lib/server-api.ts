/** What a part of the page needs to read the Server itself; App sets it for everything below it. */
export const SERVER_API = Symbol("server-api");
export interface ServerApi {
  fetch: typeof fetch;
  base: string;
  /** The Server answered 401: the session is over. */
  onSignedOut(): void;
}
