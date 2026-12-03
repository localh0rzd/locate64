import { describe, expect, it } from "vitest";
import { loadSession } from "../src/lib/bootstrap";

const reply = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

/** A Server answering `databases` for the list and a signed-in User. */
function fetcher(databases: unknown): typeof fetch {
  return (async (url: string) => {
    if (url.endsWith("api/v1/server-info")) return reply({ name: "Home", version: "1", guest_access: false, guest_has_access: false, sign_in_methods: ["password"] });
    if (url.endsWith("api/v1/user")) return reply({ username: "alice", is_admin: false });
    if (url.endsWith("api/v1/databases")) return reply(databases);
    return reply({}, 404);
  }) as unknown as typeof fetch;
}

async function permission(databases: unknown) {
  const result = await loadSession(fetcher(databases), "http://h.example/");
  if (result.state !== "ready") throw new Error(result.state);
  return result.session.contentPermission;
}

describe("the content Permission input of the session", () => {
  it("is held when any listed Database says content", async () => {
    expect(await permission([{ name: "a", content: false }, { name: "b", content: true }])).toBe(true);
  });

  it("is not held when every listed Database says no content", async () => {
    expect(await permission([{ name: "a", content: false }, { name: "b", content: false }])).toBe(false);
  });

  it("is not held with no Databases listed", async () => {
    expect(await permission([])).toBe(false);
  });

  it("is left to the Server's 403 when the list does not say (an older Server)", async () => {
    expect(await permission([{ name: "a" }])).toBe(true);
  });
});
