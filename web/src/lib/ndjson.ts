/** How reading ended: to the end of the body, by the callback, or at a line that was not JSON. */
export type NdjsonEnd = "ended" | "stopped" | "broken";

/**
 * Reads newline-delimited JSON from `body`, handing each value to `onValue`
 * (return false to stop). Lines split across chunks are joined.
 */
export async function readNdjson(
  body: ReadableStream<Uint8Array>,
  onValue: (value: unknown) => boolean,
): Promise<NdjsonEnd> {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let pending = "";
  // Returns the outcome if the line ends reading.
  const line = (text: string): NdjsonEnd | undefined => {
    if (text.trim() === "") return undefined;
    let value: unknown;
    try {
      value = JSON.parse(text);
    } catch {
      return "broken";
    }
    return onValue(value) ? undefined : "stopped";
  };
  try {
    for (;;) {
      const { done, value } = await reader.read();
      pending += decoder.decode(value, { stream: !done });
      let newline: number;
      while ((newline = pending.indexOf("\n")) >= 0) {
        const outcome = line(pending.slice(0, newline));
        pending = pending.slice(newline + 1);
        if (outcome) return outcome;
      }
      if (done) return line(pending) ?? "ended";
    }
  } finally {
    reader.cancel().catch(() => {});
  }
}
