import { fireEvent, screen, within } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import { built, json, openSettings, settle, type Request, type Route } from "./settings-support";

const route: Route = (r: Request) => (r.path === "api/v1/user/effective-rules" ? json([]) : undefined);

const footer = () => within(screen.getByRole("contentinfo"));
const footerButton = () => footer().getByRole("button");
const limit = () => screen.getByLabelText("Entries to keep") as HTMLInputElement;
const type = async (value: string) => {
  await fireEvent.input(limit(), { target: { value } });
  await settle();
};

describe.skipIf(!built)("the Settings footer", () => {
  it("reads Close, and Save (the accent button) while typed text is pending", async () => {
    await openSettings({ admin: false, route });
    expect(footerButton().textContent).toBe("Close");
    expect(footerButton().classList.contains("accent")).toBe(false);
    await type("77");
    expect(footerButton().textContent).toBe("Save");
    expect(footerButton().classList.contains("accent")).toBe(true);
    await fireEvent.change(limit());
    await settle();
    expect(footerButton().textContent).toBe("Close");
  });

  it("closes through the model when pressed, saving what is pending first", async () => {
    const { host, back } = await openSettings({ admin: false, route });
    await type("77");
    const send = vi.spyOn(host, "send");
    await fireEvent.click(footerButton());
    await settle();
    expect(send).toHaveBeenCalledWith("FooterPressed");
    expect(back).toHaveBeenCalledOnce();
    expect(host.view().history.limit).toBe(77);
  });

  it.each([
    ["Escape", () => fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" })],
    ["the × button", () => fireEvent.click(within(screen.getByRole("banner")).getByRole("button"))],
    [
      "a click on the backdrop",
      async () => {
        const backdrop = document.querySelector(".settings-backdrop")!;
        await fireEvent.pointerDown(backdrop);
        await fireEvent.click(backdrop);
      },
    ],
  ])("sends CloseRequested on %s", async (_, act) => {
    const { host, back } = await openSettings({ admin: false, route });
    const send = vi.spyOn(host, "send");
    await act();
    expect(send).toHaveBeenCalledWith("CloseRequested");
    await settle();
    expect(back).toHaveBeenCalledOnce();
  });
});

const question = () => screen.queryByRole("alertdialog", { name: "Save your changes before closing?" });
const answer = (name: string) => fireEvent.click(within(question()!).getByRole("button", { name }));

describe.skipIf(!built)("the close question", () => {
  async function ask() {
    const opened = await openSettings({ admin: false, route });
    limit().focus();
    await type("77");
    await fireEvent.keyDown(limit(), { key: "Escape" });
    await settle();
    return opened;
  }

  it("asks, lists what is pending, offers one accent button, and keeps the typed text", async () => {
    const { host, back } = await ask();
    expect(question()!.textContent).toContain("History limit");
    const buttons = within(question()!).getAllByRole("button");
    expect(buttons.map((b) => b.textContent)).toEqual(["Keep editing", "Discard", "Save"]);
    expect(buttons.filter((b) => b.classList.contains("accent")).map((b) => b.textContent)).toEqual(["Save"]);
    expect(document.activeElement).toBe(buttons[0]);
    expect(back).not.toHaveBeenCalled();
    // taking the focus to the question commits nothing (the browser raises "change" then; jsdom does not)
    await fireEvent.change(limit());
    await settle();
    expect(host.view().history.limit).not.toBe(77);
    expect(host.view().footer.button).toBe("Save");
  });

  it("Keep editing and Escape stay, and leaving the field later commits it", async () => {
    const { host, back } = await ask();
    await fireEvent.change(limit());
    await answer("Keep editing");
    await settle();
    expect(question()).toBeNull();
    expect(document.activeElement).toBe(limit());
    await fireEvent.blur(limit());
    await settle();
    expect(host.view().history.limit).toBe(77);
    expect(back).not.toHaveBeenCalled();
  });

  it("after Keep editing, commits on leaving also when the text was changed back to what was held", async () => {
    const { host } = await ask();
    await fireEvent.change(limit());
    await answer("Keep editing");
    await settle();
    // the browser raises no "change" when the field ends as it was at the last one
    await type("7");
    await type("77");
    await fireEvent.blur(limit());
    await settle();
    expect(host.view().history.limit).toBe(77);
  });

  it("sends a held commit also when the field is left because it is being removed", async () => {
    const { host } = await ask();
    await fireEvent.change(limit());
    await answer("Keep editing");
    await settle();
    // as a browser does and jsdom does not: what has the focus is blurred while it is taken out of the page
    const field = limit();
    const failed = vi.fn((e: ErrorEvent) => e.preventDefault());
    window.addEventListener("error", failed);
    const removals = [Element.prototype, CharacterData.prototype].map((proto) => {
      const remove = proto.remove;
      return vi.spyOn(proto, "remove").mockImplementation(function (this: Element) {
        if (this.contains?.(field) && document.activeElement === field) field.dispatchEvent(new FocusEvent("blur"));
        remove.call(this);
      });
    });
    // a script's click: the focus is not moved first
    (within(screen.getByRole("navigation", { name: "Settings categories" })).getByRole("button", { name: "Account" }) as HTMLButtonElement).click();
    await settle();
    removals.forEach((r) => r.mockRestore());
    window.removeEventListener("error", failed);
    expect(field.isConnected).toBe(false);
    expect(failed).not.toHaveBeenCalled();
    expect(host.view().history.limit).toBe(77);
  });

  it("gives the focus back to the field after a Save that the window stays open for", async () => {
    const { back } = await openSettings({ admin: false, route });
    limit().focus();
    await type("abc");
    await fireEvent.keyDown(limit(), { key: "Escape" });
    await settle();
    await answer("Save");
    await settle();
    expect(back).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(limit());
  });

  it.each(["Keep editing", "Save"])("asked from the backdrop, gives the focus to the dialog after %s", async (name) => {
    await openSettings({ admin: false, route });
    await type("abc");
    // a click on the backdrop leaves the focus on the page
    (document.activeElement as HTMLElement).blur();
    const backdrop = document.querySelector(".settings-backdrop")!;
    await fireEvent.pointerDown(backdrop);
    await fireEvent.click(backdrop);
    await settle();
    await answer(name);
    await settle();
    expect(document.activeElement).toBe(screen.getByRole("dialog"));
  });

  it("is not asked for the Escape of an input method", async () => {
    const { host } = await openSettings({ admin: false, route });
    const send = vi.spyOn(host, "send");
    await fireEvent.keyDown(limit(), { key: "Escape", keyCode: 229 });
    expect(send).not.toHaveBeenCalled();
  });

  it("Escape in the question keeps editing", async () => {
    const { back } = await ask();
    await fireEvent.keyDown(within(question()!).getByRole("button", { name: "Keep editing" }), { key: "Escape" });
    await settle();
    expect(question()).toBeNull();
    expect(back).not.toHaveBeenCalled();
  });

  it("Discard drops the typed text and closes", async () => {
    const { host, back } = await ask();
    const before = host.view().history.limit;
    await answer("Discard");
    await settle();
    expect(back).toHaveBeenCalledOnce();
    expect(host.view().history.limit).toBe(before);
    expect(host.view().footer.button).toBe("Close");
  });

  it("Save writes it and closes", async () => {
    const { host, back } = await ask();
    await answer("Save");
    await settle();
    expect(back).toHaveBeenCalledOnce();
    expect(host.view().history.limit).toBe(77);
  });

  it("is not asked for a confirmation's own Escape", async () => {
    const { host, back } = await openSettings({ admin: false, route });
    await fireEvent.click(screen.getByRole("button", { name: "Clear History" }));
    await settle();
    const send = vi.spyOn(host, "send");
    await fireEvent.keyDown(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Cancel" }), { key: "Escape" });
    await settle();
    expect(send).not.toHaveBeenCalledWith("CloseRequested");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(back).not.toHaveBeenCalled();
  });
});
