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
      return {
        UpdateProgressReported: {
          source,
          report: {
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
          },
        },
      };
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
