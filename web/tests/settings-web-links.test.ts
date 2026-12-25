import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, screen, within } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import { built, json, openSettings, settle, type Request, type Route } from "./settings-support";

const ADMIN_LIST = [{ prefix: "/media", url: "https://files.example/media" }];
const OWN_LIST = [{ prefix: "/media/pics", url: "https://mine.example/pics" }];

/** A Server that lists the two Web link lists and takes stores as `store` says. */
function server(store: Route = () => json({}), lists = { admin: ADMIN_LIST, own: OWN_LIST }): Route {
  return (r: Request) => {
    if (r.path === "api/v1/web-links" && r.method === "GET") return json(lists);
    if (r.path === "api/v1/admin/web-links" || r.path === "api/v1/web-links/own") return store(r);
    return undefined;
  };
}

async function open(admin: boolean, route: Route = server()) {
  const opened = await openSettings({ admin, route, category: "WebLinks" });
  await settle();
  return opened;
}

const list = (name: string) => within(screen.getByRole("group", { name }));
/** Types `value` into the field and leaves it (Return or the focus moving on). */
async function commit(field: HTMLElement, value: string) {
  await fireEvent.input(field, { target: { value } });
  await fireEvent.change(field);
  await settle();
}

const values = (group: ReturnType<typeof list>, label: string) => group.getAllByLabelText(label).map((e) => (e as HTMLInputElement).value);

describe.skipIf(!built)("Settings: Web links", () => {
  it("loads both lists when the category opens, the Admin's read-only for a User", async () => {
    const { requests } = await open(false);
    expect(requests.filter((r) => r.path === "api/v1/web-links")).toHaveLength(1);
    const admin = list("Links set by the Admin (read-only)");
    expect(values(admin, "Path prefix")).toEqual(["/media"]);
    expect(values(admin, "Web address")).toEqual(["https://files.example/media"]);
    expect(admin.getAllByLabelText("Web address").every((e) => (e as HTMLInputElement).readOnly || (e as HTMLInputElement).disabled)).toBe(true);
    expect(admin.queryByRole("button", { name: "Save" })).toBeNull();
    expect(values(list("Your own links, which win over the Admin's"), "Web address")).toEqual(["https://mine.example/pics"]);
  });

  it("stores the Admin's list when a field is done, with the session and the CSRF header", async () => {
    const { requests } = await open(true);
    const group = list("Links for everyone");
    expect(group.queryByRole("button", { name: "Save" })).toBeNull();
    await fireEvent.input(group.getByLabelText("Web address"), { target: { value: "https://other.example/media" } });
    await settle();
    expect(requests.filter((r) => r.method === "PUT")).toEqual([]);
    await fireEvent.change(group.getByLabelText("Web address"));
    await settle();
    const puts = requests.filter((r) => r.method === "PUT");
    expect(puts).toHaveLength(1);
    expect(puts[0].path).toBe("api/v1/admin/web-links");
    expect(puts[0].body).toEqual({ links: [{ prefix: "/media", url: "https://other.example/media" }] });
    expect(puts[0].headers).toMatchObject({ "x-locate64-csrf": "1", "content-type": "application/json" });
  });

  it("lets a User add an own link and stores only that list", async () => {
    const { requests } = await open(false);
    const group = list("Your own links, which win over the Admin's");
    await fireEvent.input(group.getByLabelText("New path prefix"), { target: { value: "/media/docs" } });
    await fireEvent.input(group.getByLabelText("New web address"), { target: { value: "https://mine.example/docs" } });
    await fireEvent.click(group.getByRole("button", { name: "Add link" }));
    await settle();
    const put = requests.find((r) => r.method === "PUT")!;
    expect(put.path).toBe("api/v1/web-links/own");
    expect(put.body.links.map((l: { prefix: string }) => l.prefix)).toEqual(["/media/pics", "/media/docs"]);
    expect((group.getByLabelText("New path prefix") as HTMLInputElement).value).toBe("");
  });

  it("marks a row the model finds wrong and sends nothing", async () => {
    const { requests } = await open(false);
    const group = list("Your own links, which win over the Admin's");
    await commit(group.getByLabelText("Web address"), "ftp://mine.example");
    expect(group.getByText("Enter an http or https address without ? or #")).toBeTruthy();
    expect(requests.filter((r) => r.method === "PUT")).toEqual([]);
  });

  it("leaves Enter to the input method while text is being composed", async () => {
    const { requests } = await open(false);
    const group = list("Your own links, which win over the Admin's");
    for (const [label, value] of [["Path prefix", "/half"], ["Web address", "https://half.example/"]]) {
      const field = group.getByLabelText(label);
      await fireEvent.input(field, { target: { value } });
      await fireEvent.keyDown(field, { key: "Enter", isComposing: true });
      await fireEvent.keyDown(field, { key: "Enter", keyCode: 229 });
    }
    await settle();
    expect(requests.filter((r) => r.method === "PUT")).toHaveLength(0);
    await fireEvent.keyDown(group.getByLabelText("Web address"), { key: "Enter" });
    await settle();
    expect(requests.filter((r) => r.method === "PUT")).toHaveLength(1);
  });

  it("keeps room for Saving… so that leaving a field moves nothing", async () => {
    let answer = () => {};
    const stored = new Promise<void>((resolve) => (answer = resolve));
    const slow: Route = async () => {
      await stored;
      return json({});
    };
    await open(false, server(slow));
    const group = list("Your own links, which win over the Admin's");
    const line = () => screen.getByRole("group", { name: "Your own links, which win over the Admin's" }).querySelector("[aria-live]")!;
    const status = line();
    expect(status.textContent).toBe("");
    const mark = screen.getByRole("group", { name: "Your own links, which win over the Admin's" }).querySelector(".save-mark")!;
    expect(mark.textContent!.trim()).toBe("");
    await commit(group.getByLabelText("Web address"), "https://mine.example/new");
    expect(line()).toBe(status);
    // the row says it; the list's line is for a store no row is in (a removal)
    expect(mark.textContent!.trim()).toBe("Saving…");
    expect(status.textContent).toBe("");
    answer();
    await settle();
    expect(mark.textContent!.trim()).toBe("✓ Saved");
    const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
    expect(css).toMatch(/\.web-links-status\s*\{[^}]*min-height:/);
    expect(css).toMatch(/\.save-mark\s*\{[^}]*width:/);
    // on a phone the row is a grid with the mark beside the first field: it takes no line of its own
    expect(css).toMatch(/@media \(max-width: 640px\) \{\s*\.web-links li \{[^}]*display: grid/);
    expect(status.classList.contains("web-links-status")).toBe(true);
  });

  it("says Saving… on the list's line for a removal, which no row can", async () => {
    await open(false, server(() => new Promise<never>(() => {})));
    const group = list("Your own links, which win over the Admin's");
    await fireEvent.click(group.getByRole("button", { name: "Remove" }));
    await fireEvent.click(within(group.getByRole("alertdialog")).getByRole("button", { name: "Remove web link" }));
    await settle();
    expect(screen.getByRole("group", { name: "Your own links, which win over the Admin's" }).querySelector("[aria-live]")!.textContent).toBe("Saving…");
    // the dialog's announcer says it, so the live line must not say it again
    expect(document.querySelector(".save-announcer")!.textContent).toBe("Saving…");
    expect(group.getByText("Saving…", { selector: "span" }).getAttribute("aria-hidden")).toBe("true");
  });

  it("asks before it removes a link, and stores the list without it once confirmed", async () => {
    const { requests } = await open(false);
    const group = list("Your own links, which win over the Admin's");
    await fireEvent.click(group.getByRole("button", { name: "Remove" }));
    expect(group.getByRole("alertdialog").textContent).toContain("Remove the web link for /media/pics?");
    await fireEvent.click(group.getByRole("button", { name: "Cancel" }));
    expect(group.queryByRole("alertdialog")).toBeNull();
    await fireEvent.click(group.getByRole("button", { name: "Remove" }));
    expect(requests.filter((r) => r.method === "PUT")).toEqual([]);
    await fireEvent.click(group.getByRole("button", { name: "Remove web link" }));
    await settle();
    expect(requests.find((r) => r.method === "PUT")!.body).toEqual({ links: [] });
  });

  it("shows the field problem of the Server's 400 on the row it names", async () => {
    await open(
      true,
      server(() =>
        json({ code: "invalid_web_links", args: { errors: [{ field: "links[0].prefix", problem: "duplicate_prefix" }] } }, 400),
      ),
    );
    await commit(list("Links for everyone").getByLabelText("Web address"), "https://other.example/media");
    expect(list("Links for everyone").getByText("Another link already uses this path")).toBeTruthy();
    expect(values(list("Links for everyone"), "Web address")).toEqual(["https://other.example/media"]);
  });

  it("says when the lists could not be loaded, and asks again on Try again", async () => {
    let fail = true;
    const { requests } = await open(false, (r) => (r.path === "api/v1/web-links" && fail ? json({}, 500) : server()(r)));
    expect(screen.getByRole("alert").textContent).toBe("The links could not be loaded");
    fail = false;
    await fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await settle();
    expect(requests.filter((r) => r.path === "api/v1/web-links")).toHaveLength(2);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(list("Links set by the Admin (read-only)").getAllByLabelText("Path prefix")).toHaveLength(1);
  });

  it("ends the window on a 401 like the other Server calls", async () => {
    const { signedOut } = await open(false, (r) => (r.path === "api/v1/web-links" ? json({}, 401) : undefined));
    expect(signedOut).toHaveBeenCalled();
  });

  it("shows the address a path gets, and the link that decided it", async () => {
    await open(false);
    await fireEvent.input(screen.getByLabelText("Try a path"), { target: { value: "/media/pics/a.jpg" } });
    expect(screen.getByRole("status").textContent).toContain("https://mine.example/pics/a.jpg");
    expect(screen.getByRole("status").textContent).toContain("Matched your own link 1");
    await fireEvent.input(screen.getByLabelText("Try a path"), { target: { value: "/elsewhere/a.jpg" } });
    expect(screen.getByRole("status").textContent).toContain("No web link for this path");
  });

  it("adds a row for a folder when the search window asks for an own link", async () => {
    const { host } = await open(false);
    host.send({ OwnWebLinkRequested: { server: "https://h.example/locate64", prefix: "/media/docs" } });
    await settle();
    const group = list("Your own links, which win over the Admin's");
    expect(values(group, "Path prefix")).toEqual(["/media/pics", "/media/docs"]);
    expect(document.activeElement).toBe(group.getAllByLabelText("Web address")[1]);
  });
});
