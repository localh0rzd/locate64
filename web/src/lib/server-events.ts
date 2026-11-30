import type { ModelEvent } from "./types";

/** The names of the Server's SSE events the app listens for (`GET /api/v1/events`). */
export const SERVER_EVENT_NAMES = [
  "update_started",
  "update_progress",
  "update_detail",
  "update_finished",
  "update_failed",
  "update_cancelled",
  "index_updated",
  "resync",
] as const;

/** The full progress of an `update_detail` event, as the models take it; `nowSecs` is the event clock. */
function reportFrom(data: any, nowSecs: number) {
  return {
    progress: {
      phase: data.phase,
      files: data.files ?? 0,
      folders: data.folders ?? 0,
      bytes: data.bytes ?? 0,
      errors: data.errors ?? 0,
      recent_dir: data.recent_dir ?? "",
      started: data.started ?? nowSecs,
    },
    previous_entries: data.previous_entries ?? null,
    now: nowSecs,
  };
}

/** The model event for one SSE event, or `null` when the model has no use for it. */
export function modelEventFor(name: string, data: any, nowSecs: number): ModelEvent | null {
  const source = typeof data?.database === "string" ? data.database : null;
  if (name === "resync" || source === null) return null;
  switch (name) {
    case "update_started":
      return { UpdatePhaseReported: { source, phase: "scanning" } };
    case "update_progress":
      return { UpdatePhaseReported: { source, phase: data.phase } };
    case "update_detail":
      return { UpdateProgressReported: { source, report: reportFrom(data, nowSecs) } };
    case "update_finished":
      return { UpdateFinished: { source, outcome: "Succeeded", now: nowSecs } };
    case "update_failed":
      return { UpdateFinished: { source, outcome: "Failed", now: nowSecs } };
    case "update_cancelled":
      return { UpdateFinished: { source, outcome: "Cancelled", now: nowSecs } };
    case "index_updated":
      return { IndexUpdated: { source } };
    default:
      return null;
  }
}

/**
 * The Settings model's event for one SSE event of `server` (the Server's URL
 * as Settings knows it): the Admin's full progress and the ends of Updates.
 * Everything else is the search window's alone.
 */
export function settingsEventFor(name: string, data: any, server: string, nowSecs: number): ModelEvent | null {
  const database = typeof data?.database === "string" ? data.database : null;
  if (database === null) return null;
  const now = { secs_since_epoch: nowSecs, nanos_since_epoch: 0 };
  switch (name) {
    case "update_detail":
      return { ServerUpdateDetailReceived: { server, database, report: reportFrom(data, nowSecs) } };
    case "update_finished":
      return { ServerUpdateFinished: { server, database, outcome: "Succeeded", now } };
    case "update_failed":
      return { ServerUpdateFinished: { server, database, outcome: "Failed", now } };
    case "update_cancelled":
      return { ServerUpdateFinished: { server, database, outcome: "Cancelled", now } };
    default:
      return null;
  }
}
