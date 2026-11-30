import { describe, expect, it } from "vitest";
import { readNdjson } from "../src/lib/ndjson";

function streamOf(chunks: string[]): ReadableStream<Uint8Array> {
  const enc = new TextEncoder();
  return new ReadableStream({
    start(controller) {
      for (const c of chunks) controller.enqueue(enc.encode(c));
      controller.close();
    },
  });
}

async function collect(stream: ReadableStream<Uint8Array>): Promise<unknown[]> {
  const out: unknown[] = [];
  await readNdjson(stream, (value) => {
    out.push(value);
    return true;
  });
  return out;
}

describe("readNdjson", () => {
  it("yields one value per line, joining lines split across chunks", async () => {
    const out = await collect(streamOf(['{"type":"hea', 'der"}\n{"type":"hits","n":1}\n{"ty', 'pe":"trailer"}\n']));
    expect(out).toEqual([{ type: "header" }, { type: "hits", n: 1 }, { type: "trailer" }]);
  });

  it("keeps a multi-byte character that is split between chunks", async () => {
    const bytes = new TextEncoder().encode('{"p":"ä/ö"}\n');
    const stream = new ReadableStream<Uint8Array>({
      start(c) {
        c.enqueue(bytes.slice(0, 7));
        c.enqueue(bytes.slice(7));
        c.close();
      },
    });
    expect(await collect(stream)).toEqual([{ p: "ä/ö" }]);
  });

  it("reads a last line that has no newline and skips blank lines", async () => {
    expect(await collect(streamOf(['{"a":1}\n\n{"a":2}']))).toEqual([{ a: 1 }, { a: 2 }]);
  });

  it("stops when the callback says so and reports it", async () => {
    const seen: unknown[] = [];
    const finished = await readNdjson(streamOf(['{"a":1}\n{"a":2}\n']), (v) => {
      seen.push(v);
      return false;
    });
    expect(seen).toEqual([{ a: 1 }]);
    expect(finished).toBe("stopped");
  });

  it("reports a line that is not JSON as a broken stream", async () => {
    const finished = await readNdjson(streamOf(['{"a":1}\nnot json\n{"a":3}\n']), () => true);
    expect(finished).toBe("broken");
  });
});
