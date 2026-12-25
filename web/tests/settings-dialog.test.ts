import { fireEvent, screen, within } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import { built, json, openSettings, settle } from "./settings-support";

const nav = () => within(screen.getByRole("navigation", { name: "Settings categories" }));
const names = () => nav().getAllByRole("button").map((b) => b.getAttribute("aria-labelledby") && document.getElementById(b.getAttribute("aria-labelledby")!)!.textContent);
const route = (r: { path: string }) => (r.path === "api/v1/user/effective-rules" ? json([]) : undefined);

describe.skipIf(!built)("Settings dialog", () => {
  it("is a modal dialog titled Settings with the category list beside the open category", async () => {
    await openSettings({ admin: true });
    const dialog = screen.getByRole("dialog", { name: "Settings" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(within(dialog).getByRole("heading", { name: "Appearance" })).toBeTruthy();
    // only the open category's sections are shown
    expect(within(dialog).queryByRole("heading", { name: "Administration" })).toBeNull();
  });

  it("lists the Admin's categories with their notes, everyday first and Server last", async () => {
    await openSettings({ admin: true });
    expect(names()).toEqual(["General", "Indexed folders", "Opening files", "Account", "Server"]);
    expect(nav().getByRole("button", { name: "Indexed folders" }).textContent).toContain("The folders and Databases that are searched.");
  });

  it("lists the User's categories", async () => {
    await openSettings({ admin: false, route });
    expect(names()).toEqual(["General", "What you can search", "Opening files", "Account"]);
  });

  it("lists the Guest's categories, Sign in first", async () => {
    await openSettings({ admin: false, viewer: "guest", route });
    expect(names()).toEqual(["Sign in", "General", "What guests see"]);
  });

  it("shows another category's sections when it is chosen, and marks it as the current one", async () => {
    await openSettings({ admin: true });
    await fireEvent.click(nav().getByRole("button", { name: "Server" }));
    await settle();
    expect(screen.getByRole("heading", { name: "Administration" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Appearance" })).toBeNull();
    expect(nav().getByRole("button", { name: "Server" }).getAttribute("aria-current")).toBe("true");
    expect(nav().getByRole("button", { name: "General" }).getAttribute("aria-current")).toBeNull();
  });

  it("opens on the category the model was asked for", async () => {
    await openSettings({ admin: false, category: "Account", route });
    expect(screen.getByRole("heading", { name: "API tokens" })).toBeTruthy();
  });

  it("gives the Guest a Sign in action in the first category", async () => {
    const { signIn } = await openSettings({ admin: false, viewer: "guest", route });
    expect(nav().getByRole("button", { name: "Sign in" }).getAttribute("aria-current")).toBe("true");
    await fireEvent.click(within(screen.getByRole("region", { name: "Sign in" })).getByRole("button", { name: "Sign in" }));
    expect(signIn).toHaveBeenCalledOnce();
  });

  it("closes on Escape, on the close button and on a click on the backdrop, but not on a click inside", async () => {
    const { back } = await openSettings({ admin: false, route });
    await fireEvent.click(screen.getByRole("dialog"));
    expect(back).not.toHaveBeenCalled();
    await fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(back).toHaveBeenCalledTimes(1);
    await fireEvent.click(within(screen.getByRole("banner")).getByRole("button", { name: "Close" }));
    expect(back).toHaveBeenCalledTimes(2);
    await fireEvent.pointerDown(document.querySelector(".settings-backdrop")!);
    await fireEvent.click(document.querySelector(".settings-backdrop")!);
    expect(back).toHaveBeenCalledTimes(3);
  });

  it("keeps Tab inside the dialog", async () => {
    await openSettings({ admin: false, route });
    const dialog = screen.getByRole("dialog");
    const items = [...dialog.querySelectorAll<HTMLElement>("button, input, select, a[href]")].filter((e) => !e.hasAttribute("disabled"));
    items.at(-1)!.focus();
    await fireEvent.keyDown(items.at(-1)!, { key: "Tab" });
    expect(document.activeElement).toBe(items[0]);
    await fireEvent.keyDown(items[0]!, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(items.at(-1));
  });

  it("still closes on Escape when the focused button is gone and focus fell to the page", async () => {
    const { back } = await openSettings({ admin: false, route });
    await fireEvent.click(screen.getByRole("button", { name: "Clear History" }));
    expect(document.activeElement).not.toBe(document.body);
    screen.getByRole("button", { name: "Clear History" }).remove();
    (document.activeElement as HTMLElement | null)?.blur();
    await fireEvent.keyDown(document.body, { key: "Escape" });
    expect(back).toHaveBeenCalledTimes(1);
  });

  it("brings Tab back into the dialog when focus is on the page", async () => {
    await openSettings({ admin: false, route });
    (document.activeElement as HTMLElement).blur();
    await fireEvent.keyDown(document.body, { key: "Tab" });
    const dialog = screen.getByRole("dialog");
    expect(dialog.contains(document.activeElement) && document.activeElement !== dialog).toBe(true);
  });

  it("wraps Tab over what is rendered: a summary counts, what is in a closed details or hidden does not", async () => {
    await openSettings({ admin: false, route });
    // the footer is last in the dialog
    const area = document.querySelector(".settings-footer")!;
    area.insertAdjacentHTML("beforeend", '<details><summary>more</summary><button>inner</button></details><button hidden>gone</button>');
    const summary = area.querySelector("summary")!;
    summary.focus();
    await fireEvent.keyDown(summary, { key: "Tab" });
    // the summary is the last item: Tab wraps to the first
    expect(document.activeElement).toBe(screen.getByRole("dialog").querySelector("button"));
  });

  it("uses no inline style markup (the CSP forbids it)", async () => {
    await openSettings({ admin: true });
    expect(document.querySelector("[style]")).toBeNull();
  });
});
