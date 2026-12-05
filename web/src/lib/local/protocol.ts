import type { LocalAnswer, RestoreOutcome, SearchRequest, SyncOutcome, SyncRequest, SyncService } from "./service";
import { ServiceError } from "./service";
import type { StoreKey } from "./opfs";

/** What the page asks of the Worker. `id` pairs the answers with the request. */
export type WorkerRequest =
  | { id: number; op: "sync"; request: SyncRequest }
  | { id: number; op: "restore"; request: { key: StoreKey; base: string; database: string } }
  | { id: number; op: "discard"; request: { key: StoreKey; database: string } }
  | { id: number; op: "wipe"; key: StoreKey }
  | { id: number; op: "stored"; request: { key: StoreKey; database: string } }
  | { id: number; op: "search"; request: SearchRequest }
  | { id: number; op: "cancel"; target: number };

/** What the Worker answers: progress any number of times, then one result or error. */
export type WorkerMessage =
  | { type: "ready" }
  | { type: "unavailable"; reason: string }
  /** The Worker starts loading or assembling a Synced index and answers nothing else until `free`. */
  | { type: "busy"; database: string }
  | { type: "free"; database: string }
  | { id: number; type: "progress"; percent: number }
  | { id: number; type: "result"; value: unknown }
  | { id: number; type: "error"; kind: string; message: { id: string; args?: unknown } | null };

export type ResultOf = {
  sync: SyncOutcome;
  restore: RestoreOutcome;
  discard: null;
  wipe: null;
  stored: number;
  search: LocalAnswer;
};

/**
 * Runs one request against the service and posts the answers. Requests that
 * can be cancelled register an AbortController under their id in `running`.
 * Nothing is posted for a request that was cancelled: its answer would be late.
 */
export async function handle(
  service: SyncService,
  message: WorkerRequest,
  post: (m: WorkerMessage) => void,
  running: Map<number, AbortController>,
): Promise<void> {
  if (message.op === "cancel") {
    running.get(message.target)?.abort();
    return;
  }
  const controller = new AbortController();
  running.set(message.id, controller);
  const done = (value: unknown) => {
    if (!controller.signal.aborted) post({ id: message.id, type: "result", value });
  };
  try {
    switch (message.op) {
      case "sync":
        done(await service.sync(message.request, controller.signal, (percent) => {
          if (!controller.signal.aborted) post({ id: message.id, type: "progress", percent });
        }));
        break;
      case "restore":
        done(await service.restore(message.request, controller.signal));
        break;
      case "discard":
        await service.discard(message.request);
        done(null);
        break;
      case "wipe":
        await service.wipe(message.key);
        done(null);
        break;
      case "stored":
        done(await service.stored(message.request));
        break;
      case "search":
        done(service.search(message.request));
        break;
    }
  } catch (e) {
    if (!controller.signal.aborted) {
      const err = e instanceof ServiceError ? e : new ServiceError("other");
      post({ id: message.id, type: "error", kind: err.kind, message: err.detail });
    }
  } finally {
    running.delete(message.id);
  }
}
