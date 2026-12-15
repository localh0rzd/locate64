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

describe("a view that does not change the Query", () => {
  it("leaves a selection the User made before its key came up (Ctrl+A while results stream in)", async () => {
    const view = { query: "tone", cursor: 4, suggestions: [], history: null, save_targets: [] } as unknown as ViewState;
    const bar = render(QueryBar, { view, send: () => {} });
    const input = screen.getByRole("combobox") as HTMLInputElement;
    input.focus();
    await bar.rerender({ view: { ...view }, send: () => {} }); // the view of the focus, which places the caret
    await tick();
    input.setSelectionRange(0, 4); // Ctrl+A goes down; the model still has the caret at the end
    await bar.rerender({ view: { ...view, searching: false } as ViewState, send: () => {} });
    await tick();
    expect([input.selectionStart, input.selectionEnd]).toEqual([0, 4]);
  });

  it("still moves the caret when the model moves its cursor", async () => {
    const view = { query: "tone", cursor: 4, suggestions: [], history: null, save_targets: [] } as unknown as ViewState;
    const bar = render(QueryBar, { view, send: () => {} });
    const input = screen.getByRole("combobox") as HTMLInputElement;
    input.focus();
    await bar.rerender({ view: { ...view, cursor: 1 } as ViewState, send: () => {} });
    await tick();
    expect([input.selectionStart, input.selectionEnd]).toEqual([1, 1]);
  });
});

describe("a Query error and a Saved-search notice", () => {
  it("share one overlay column, so neither covers the other", () => {
    const view = { query: "a", cursor: 1, suggestions: [], history: null, save_targets: [], query_error: { id: "x", args: {} }, saved_search_notice: { id: "y", args: {} } } as unknown as ViewState;
    render(QueryBar, { view, send: () => {} });
    const column = document.querySelector(".toolbar-overlays")!;
    expect(column.querySelectorAll("p")).toHaveLength(2);
  });
});

describe("the clear button", () => {
  /** QueryBar with a fixed view, for what the field offers. */
  function field(query: string, sent: ModelEvent[] = []) {
    const view = { query, cursor: [...query].length, suggestions: [], history: null, save_targets: [] } as unknown as ViewState;
    render(QueryBar, { view, send: (e: ModelEvent) => void sent.push(e) });
    return screen.getByRole("combobox") as HTMLInputElement;
  }
  const clearButton = () => document.querySelector<HTMLElement>(".query-field .clear-query");

  it("clears the Query and keeps the focus in the field", async () => {
    const sent: ModelEvent[] = [];
    const input = field("tone", sent);
    await fireEvent.click(screen.getByRole("button", { name: "Clear Query" }));
    expect(sent).toContainEqual({ QueryChanged: "" });
    expect(document.activeElement).toBe(input);
  });

  it("keeps its slot, hidden, while the Query is empty", () => {
    field("");
    const clear = clearButton()!;
    expect(clear).not.toBeNull();
    // not a tab stop and not read out, but still in the layout: it only turns invisible
    expect(clear.getAttribute("aria-hidden")).toBe("true");
    expect(clear.tabIndex).toBe(-1);
    expect(clear.classList.contains("vacant")).toBe(true);
    cleanup();
    field("a");
    expect(clearButton()!.classList.contains("vacant")).toBe(false);
  });
});
