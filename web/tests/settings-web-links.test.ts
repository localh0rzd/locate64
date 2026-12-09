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

  it("lets the Admin edit the list for everyone and stores it with the session and the CSRF header", async () => {
    const { requests } = await open(true);
    const group = list("Links for everyone");
    const save = group.getByRole("button", { name: "Save" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    await fireEvent.input(group.getByLabelText("Web address"), { target: { value: "https://other.example/media" } });
    expect(save.disabled).toBe(false);
    await fireEvent.click(save);
    await settle();
    const put = requests.find((r) => r.method === "PUT")!;
    expect(put.path).toBe("api/v1/admin/web-links");
    expect(put.body).toEqual({ links: [{ prefix: "/media", url: "https://other.example/media" }] });
    expect(put.headers).toMatchObject({ "x-locate64-csrf": "1", "content-type": "application/json" });
    expect((list("Links for everyone").getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("lets a User add an own link and stores only that list", async () => {
    const { requests } = await open(false);
    const group = list("Your own links, which win over the Admin's");
    await fireEvent.input(group.getByLabelText("New path prefix"), { target: { value: "/media/docs" } });
    await fireEvent.input(group.getByLabelText("New web address"), { target: { value: "https://mine.example/docs" } });
    await fireEvent.click(group.getByRole("button", { name: "Add link" }));
    await fireEvent.click(group.getByRole("button", { name: "Save" }));
    await settle();
    const put = requests.find((r) => r.method === "PUT")!;
    expect(put.path).toBe("api/v1/web-links/own");
    expect(put.body.links.map((l: { prefix: string }) => l.prefix)).toEqual(["/media/pics", "/media/docs"]);
  });

  it("marks a row the model finds wrong and keeps Save off", async () => {
    await open(false);
    const group = list("Your own links, which win over the Admin's");
    await fireEvent.input(group.getByLabelText("Web address"), { target: { value: "ftp://mine.example" } });
    expect(group.getByText("Enter an http or https address without ? or #")).toBeTruthy();
    expect((group.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows the field problem of the Server's 400 on the row it names", async () => {
    await open(
      true,
      server(() =>
        json({ code: "invalid_web_links", args: { errors: [{ field: "links[0].prefix", problem: "duplicate_prefix" }] } }, 400),
      ),
    );
    const group = list("Links for everyone");
    await fireEvent.input(group.getByLabelText("Web address"), { target: { value: "https://other.example/media" } });
    await fireEvent.click(group.getByRole("button", { name: "Save" }));
    await settle();
    expect(list("Links for everyone").getByText("Another link already uses this path")).toBeTruthy();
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
