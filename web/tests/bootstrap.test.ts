import { describe, expect, it } from "vitest";
import { loadPublicUrl, loadSession, PublicUrlCache } from "../src/lib/bootstrap";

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

describe("how the User is signed in", () => {
  const signIn = async (user: unknown) => {
    const f = (async (url: string) => (url.endsWith("api/v1/user") ? reply(user) : fetcher([{ name: "a" }])(url))) as unknown as typeof fetch;
    const result = await loadSession(f, "http://h.example/");
    if (result.state !== "ready") throw new Error(result.state);
    return result.session.signIn;
  };

  it("is what GET /api/v1/user says", async () => {
    expect(await signIn({ username: "a", is_admin: false, guest: false, sign_in: "cloudflare_access" })).toBe("cloudflare_access");
    expect(await signIn({ username: "a", is_admin: false, guest: false, sign_in: "session" })).toBe("session");
  });

  it("is unknown from a Server that does not say, or something it never says", async () => {
    expect(await signIn({ username: "a", is_admin: false })).toBeNull();
    expect(await signIn({ username: "a", sign_in: "magic" })).toBeNull();
  });
});

describe("loadPublicUrl", () => {
  const answer = (body: unknown, status = 200) => (async () => new Response(JSON.stringify(body), { status })) as unknown as typeof fetch;
  it("reads the Public URL from the version endpoint, null when unset, undefined when it can't be read", async () => {
    expect(await loadPublicUrl(answer({ version: "1", public_url: "https://x.example/nas" }), "http://h.example/")).toBe("https://x.example/nas");
    expect(await loadPublicUrl(answer({ version: "1", public_url: null }), "http://h.example/")).toBeNull();
    expect(await loadPublicUrl(answer({}, 500), "http://h.example/")).toBeUndefined();
    expect(await loadPublicUrl((async () => Promise.reject(new Error("down"))) as unknown as typeof fetch, "http://h.example/")).toBeUndefined();
  });

  it("keeps a failed read apart from unset, reads again while unknown, and drops a read that was overtaken", async () => {
    let calls = 0;
    let reply: () => Promise<Response> = async () => new Response("{}", { status: 500 });
    const cache = new PublicUrlCache((async () => (calls++, reply())) as unknown as typeof fetch, "http://h.example/");
    await cache.refresh(); // the boot's read fails: unknown
    expect(calls).toBe(1);
    expect(cache.current()).toBeNull(); // answers at once, reads in the background
    await new Promise((r) => setTimeout(r, 0));
    expect(calls).toBe(2);
    reply = async () => new Response(JSON.stringify({ public_url: "https://x.example" }));
    expect(cache.current()).toBeNull();
    await new Promise((r) => setTimeout(r, 0));
    expect(cache.current()).toBe("https://x.example");
    expect(calls).toBe(3); // known: no more reads
    cache.current();
    expect(calls).toBe(3);
    // an unset answer is known too
    reply = async () => new Response(JSON.stringify({ public_url: null }));
    await cache.refresh();
    cache.current();
    expect(calls).toBe(4);
    // a slow read overtaken by a newer one does not win
    let release!: () => void;
    reply = () => new Promise((r) => (release = () => r(new Response(JSON.stringify({ public_url: "https://old.example" })))));
    const slow = cache.refresh();
    reply = async () => new Response(JSON.stringify({ public_url: "https://new.example" }));
    await cache.refresh();
    release();
    await slow;
    expect(cache.current()).toBe("https://new.example");
  });

  it("keeps a known value when a later read (a re-boot) fails", async () => {
    let reply: () => Promise<Response> = async () => new Response(JSON.stringify({ public_url: "https://x.example" }));
    const cache = new PublicUrlCache((async () => reply()) as unknown as typeof fetch, "http://h.example/");
    await cache.refresh();
    reply = async () => new Response("{}", { status: 500 });
    await cache.refresh();
    expect(cache.current()).toBe("https://x.example");
  });
});
