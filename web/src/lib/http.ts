/** Every state-changing request carries this header (`x-locate64-csrf`); the Server refuses cookie-authenticated writes without it. */
export const CSRF_HEADER = "x-locate64-csrf";

export const JSON_WRITE_HEADERS = { "content-type": "application/json", [CSRF_HEADER]: "1" } as const;
export const WRITE_HEADERS = { [CSRF_HEADER]: "1" } as const;

/** The Server's error code of a failed response (`{"code": …}`), if it sent one. */
export async function errorCode(response: Response): Promise<string | null> {
  try {
    const body = (await response.clone().json()) as { code?: unknown };
    return typeof body.code === "string" ? body.code : null;
  } catch {
    return null;
  }
}
