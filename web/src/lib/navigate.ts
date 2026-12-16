/** Leaves the app for `url` (a seam so tests can see where the window would go). */
export function navigate(url: string): void {
  location.assign(url);
}
