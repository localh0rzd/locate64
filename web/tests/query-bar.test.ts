import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, describe, expect, it } from "vitest";
import QueryBar from "../src/components/QueryBar.svelte";
import type { ModelEvent, ViewState } from "../src/lib/types";

afterEach(cleanup);

/** QueryBar over the model's cursor rules: an edit only clamps the cursor (counted in characters), CursorMoved sets it. */
function show(sent: ModelEvent[] = []) {
  let state = { query: "", cursor: 0, suggestions: [], history: null, save_targets: [] } as unknown as ViewState;
  const send = (e: ModelEvent) => {
    sent.push(e);
    const event = e as { QueryChanged?: string; CursorMoved?: number };
    if (event.QueryChanged !== undefined) state = { ...state, query: event.QueryChanged, cursor: Math.min(state.cursor, [...event.QueryChanged].length) };
    else if (event.CursorMoved !== undefined) state = { ...state, cursor: event.CursorMoved };
    else return;
    void bar.rerender({ view: state, send });
  };
  const bar = render(QueryBar, { view: state, send });
  const input = screen.getByRole("combobox") as HTMLInputElement;
  input.focus();
  /** A keystroke up to the `input` event: the next key can go down before this one comes up. */
  const type = async (text: string) => {
    const at = input.selectionStart!;
    input.value = input.value.slice(0, at) + text + input.value.slice(at);
    input.setSelectionRange(at + text.length, at + text.length);
    await fireEvent.input(input);
    await tick();
  };
  return { input, type };
}

describe("typing a Query", () => {
  it("keeps the characters in the order typed, before any key comes up", async () => {
    const { input, type } = show();
    for (const c of "tone") await type(c);
    expect(input.value).toBe("tone");
    expect(input.selectionStart).toBe(4);
  });

  it("keeps the caret after a character outside the BMP", async () => {
    const { input, type } = show();
    for (const c of ["a", "🎬", "b"]) await type(c);
    expect(input.value).toBe("a🎬b");
    expect(input.selectionStart).toBe(4);
  });
});

describe("moving the caret", () => {
  it("reports the caret in characters when a key comes up after a character outside the BMP", async () => {
    const sent: ModelEvent[] = [];
    const { input, type } = show(sent);
    for (const c of ["a", "🎬", "b"]) await type(c);
    input.setSelectionRange(3, 3); // after the film clapper (two UTF-16 units)
    sent.length = 0;
    await fireEvent.keyUp(input);
    expect(sent).toEqual([{ CursorMoved: 2 }]);
  });
});
