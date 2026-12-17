/** Who a window is for: the Guest or a User (`viewer`), and the User's name. */
export interface Principal {
  viewer: string;
  username: string | null;
}

export function samePrincipal(a: Principal | null, b: Principal | null): boolean {
  return a !== null && b !== null && a.viewer === b.viewer && a.username === b.username;
}
