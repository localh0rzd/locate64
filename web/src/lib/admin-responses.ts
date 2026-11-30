import type { AdminResult } from "./admin-api";
import type { AdminCall } from "./types";

/** What the Server answered to an Admin call: the model's `call` (without passwords) and whether it went through. */
export interface AdminResponse {
  server: string;
  call: AdminCall;
  result: AdminResult;
}

/**
 * The answers of the Admin calls as the host receives them, for the page's
 * own forms (a password reset the Server accepted closes its form, a refused
 * one keeps it open). The desktop's Settings window does the same by looking
 * at the events it passes to the model.
 */
export class AdminResponses {
  private listeners = new Set<(response: AdminResponse) => void>();

  emit(response: AdminResponse): void {
    for (const listener of [...this.listeners]) listener(response);
  }

  subscribe(listener: (response: AdminResponse) => void): () => void {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  }
}

export const ADMIN_RESPONSES = Symbol("admin-responses");
