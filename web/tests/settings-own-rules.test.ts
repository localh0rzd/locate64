import { fireEvent, screen, within } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import { built, json, openSettings, settle, type Request } from "./settings-support";

const RULES = [
  { database: "main", access: "full", allow: [{ path: "/", permission: "content" }], deny: [], entries: 9 },
  { database: "docs", access: "restricted", allow: [{ path: "/pub", permission: "metadata" }], deny: [], entries: 2 },
];

const route = (r: Request) => (r.path === "api/v1/user/effective-rules" ? json(RULES) : undefined);

const section = (name: string) => within(screen.getByRole("region", { name }));

async function openOn(viewer: "user" | "guest", answer = route) {
  const opened = await openSettings({ admin: false, viewer, route: answer });
  opened.host.send({ SettingsOpened: { category: "WhatYouCanSearch" } });
  await settle();
  return opened;
}

describe.skipIf(!built)("What you can search / What guests see", () => {
  it("lists the folders with their pills from the Server's answer, and offers no Sign in to a User", async () => {
    const { requests } = await openOn("user");
    expect(requests.filter((r) => r.path === "api/v1/user/effective-rules")).toHaveLength(1);
    const rows = within(screen.getByRole("list", { name: "What you can search" })).getAllByRole("listitem");
    expect(rows.map((r) => r.textContent?.replace(/\s+/g, " ").trim())).toEqual(["main / search and open", "docs /pub names only"]);
    expect(screen.getByText("The Admin sets these.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Sign in to see more" })).toBeNull();
  });

  it("gives the Guest 'What guests see' and a Sign in action that shows the sign-in page", async () => {
    const { signIn, signedOut } = await openOn("guest");
    expect(screen.getByRole("list", { name: "What guests see" })).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Sign in to see more" }));
    expect(signIn).toHaveBeenCalledOnce();
    expect(signedOut).not.toHaveBeenCalled();
  });

  it("says when the list could not be loaded, and loads it again on request", async () => {
    let fail = true;
    await openOn("user", (r) => (r.path === "api/v1/user/effective-rules" ? (fail ? json({}, 500) : json(RULES)) : undefined));
    expect(section("What you can search").getByRole("alert").textContent).toBe("The list could not be loaded");
    fail = false;
    await fireEvent.click(section("What you can search").getByRole("button", { name: "Reload" }));
    await settle();
    expect(section("What you can search").queryByRole("alert")).toBeNull();
    expect(screen.getByText("main")).toBeTruthy();
  });

  it("does not end a Guest's window on a 401 the way a User's ends", async () => {
    const { signedOut } = await openOn("guest", () => json({}, 401));
    expect(signedOut).not.toHaveBeenCalled();
    expect(section("What guests see").getByRole("alert").textContent).toBe("The list could not be loaded");
  });

  it("ends a User's window on a 401", async () => {
    const { signedOut } = await openOn("user", (r) => (r.path === "api/v1/user/effective-rules" ? json({}, 401) : undefined));
    expect(signedOut).toHaveBeenCalled();
  });
});
