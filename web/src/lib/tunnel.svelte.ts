import { apiUrl } from "./base";
import { configChangedPart } from "./server-events";

/** What `GET /api/v1/admin/tunnel` says: the Tunnel's state, the last error and next try of a failure, and whether Cloudflare Access is on. */
export interface TunnelStatus {
  state: "off" | "waiting_for_admin_password" | "connecting" | "connected" | "failed";
  error: string | null;
  /** Unix seconds (the Server's clock) of the next try. */
  retry_at: number | null;
  cloudflare_access: boolean;
}

const STATES = ["off", "waiting_for_admin_password", "connecting", "connected", "failed"];

function statusOf(body: any): TunnelStatus | null {
  if (typeof body !== "object" || body === null || !STATES.includes(body.state)) return null;
  return {
    state: body.state,
    error: typeof body.error === "string" ? body.error : null,
    retry_at: typeof body.retry_at === "number" ? body.retry_at : null,
    cloudflare_access: body.cloudflare_access === true,
  };
}

/**
 * The Tunnel's state as the Admin's Settings shows it. It reads the Server again when the Server's event stream says
 * the Tunnel changed (`config_changed`, part `tunnel`) and when the stream opens again; a failed read keeps what was known.
 */
export class TunnelWatch {
  /** The last state read; `null` until one was read. */
  status = $state.raw<TunnelStatus | null>(null);
  /** The first read failed, so there is nothing to show. */
  unreadable = $state(false);
  private reads = 0;

  constructor(
    private fetcher: typeof fetch,
    private base: string,
  ) {}

  /** Reads the state; a read that a later one overtook is dropped. */
  async refresh(): Promise<void> {
    const read = ++this.reads;
    let next: TunnelStatus | null = null;
    try {
      const response = await this.fetcher(apiUrl(this.base, "api/v1/admin/tunnel"), { credentials: "same-origin" });
      if (response.ok) next = statusOf(await response.json());
    } catch {
      next = null;
    }
    if (read !== this.reads) return;
    if (next) {
      this.status = next;
      this.unreadable = false;
    } else if (this.status === null) {
      this.unreadable = true;
    }
  }

  /** Forgets what was read (the User is no longer the Admin). */
  clear(): void {
    this.reads++;
    this.status = null;
    this.unreadable = false;
  }

  /** One of the Server's events. */
  async onServerEvent(name: string, data: unknown): Promise<void> {
    if (configChangedPart(name, data) === "tunnel") await this.refresh();
  }
}
