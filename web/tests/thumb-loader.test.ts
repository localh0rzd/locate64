import { describe, expect, it } from "vitest";
import { ThumbLoader } from "../src/lib/thumb-loader";

// A Server that answers only when told to: the test sees which requests are open, in the order they were sent.
function server() {
  const open: { url: string; signal: AbortSignal; answer: (status?: number) => void }[] = [];
  const sent: string[] = [];
  const fetch = ((url: string, init?: RequestInit) => {
    sent.push(url);
    return new Promise<Response>((resolve, reject) => {
      const signal = init!.signal!;
      signal.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")));
      open.push({ url, signal, answer: (status = 200) => resolve(new Response(status === 204 ? null : "img", { status })) });
    });
  }) as unknown as typeof globalThis.fetch;
  let made = 0;
  const revoked: string[] = [];
  const objectUrls = { createObjectURL: () => `blob:${++made}`, revokeObjectURL: (u: string) => void revoked.push(u) };
  return { fetch, open, sent, objectUrls, revoked };
}
const settle = () => new Promise((r) => setTimeout(r, 0));

describe("the thumbnail loader", () => {
  it("fetches tiles in view before the overscan, whatever order they asked in", async () => {
    const s = server();
    const loader = new ThumbLoader({ fetch: s.fetch, objectUrls: s.objectUrls, concurrency: 2 });
    loader.request("far", 5, () => {});
    loader.request("near", 1, () => {});
    loader.request("in-view-a", 0, () => {});
    loader.request("in-view-b", 0, () => {});
    await settle();
    expect(s.sent).toEqual(["in-view-a", "in-view-b"]);
    s.open[0].answer();
    await settle();
    expect(s.sent.at(-1)).toBe("near");
  });

  it("drops a waiting request whose tile went away, and aborts a running one", async () => {
    const s = server();
    const loader = new ThumbLoader({ fetch: s.fetch, objectUrls: s.objectUrls, concurrency: 1 });
    const delivered: (string | null)[] = [];
    const running = loader.request("scrolled-past", 0, (src) => delivered.push(src));
    const waiting = loader.request("also-gone", 0, (src) => delivered.push(src));
    loader.request("now-in-view", 0, (src) => delivered.push(src));
    await settle();
    running.cancel();
    waiting.cancel();
    expect(s.open[0].signal.aborted).toBe(true);
    await settle();
    expect(s.sent).toEqual(["scrolled-past", "now-in-view"]);
    s.open[1].answer();
    await settle();
    expect(delivered).toEqual(["blob:1"]);
  });

  it("follows a tile's new priority after a scroll", async () => {
    const s = server();
    const loader = new ThumbLoader({ fetch: s.fetch, objectUrls: s.objectUrls, concurrency: 1 });
    loader.request("first", 0, () => {});
    const a = loader.request("was-near", 0, () => {});
    loader.request("was-far", 4, () => {}).setPriority(0);
    a.setPriority(3);
    await settle();
    s.open[0].answer();
    await settle();
    expect(s.sent).toEqual(["first", "was-far"]);
  });

  it("shows a picture asked for again at once, and remembers that a file has none", async () => {
    const s = server();
    const loader = new ThumbLoader({ fetch: s.fetch, objectUrls: s.objectUrls });
    const got: (string | null)[] = [];
    const photo = loader.request("photo", 0, (src) => got.push(src));
    const none = loader.request("text", 0, (src) => got.push(src));
    await settle();
    s.open[0].answer();
    s.open[1].answer(204);
    await settle();
    photo.cancel();
    none.cancel();
    loader.request("photo", 0, (src) => got.push(src));
    loader.request("text", 0, (src) => got.push(src));
    expect(got.sort()).toEqual(["blob:1", "blob:1", null, null]);
    expect(s.sent).toEqual(["photo", "text"]);
  });

  it("lets go of pictures no tile shows past its limit, never one a tile shows", async () => {
    const s = server();
    const loader = new ThumbLoader({ fetch: s.fetch, objectUrls: s.objectUrls, cacheSize: 1 });
    const shown = loader.request("a", 0, () => {});
    const other = loader.request("b", 0, () => {});
    await settle();
    s.open[0].answer();
    s.open[1].answer();
    await settle();
    expect(s.revoked).toEqual([]);
    other.cancel();
    expect(s.revoked).toEqual(["blob:2"]);
    shown.cancel();
    expect(s.revoked).toEqual(["blob:2"]);
  });
});
