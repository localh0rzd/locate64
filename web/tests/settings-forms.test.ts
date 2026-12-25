import { fireEvent, screen, waitFor, within } from "@testing-library/svelte";
import { describe, expect, it } from "vitest";
import { built, json, openSettings, settle, type Request, type Route } from "./settings-support";

const DATABASES = [{ name: "docs", transform: null, one_filesystem: true, schedule: null, roots: [{ scan_path: "/srv/docs", published_path: "/srv/docs", exclude: [], global_exclude: true }], remap_suggestions: [] }];

/** A Server that answers a new Database with `create`, and keeps what it was sent. */
function server(create: () => ReturnType<Route> = () => json({}, 201)): Route {
  return (r: Request) => {
    if (r.path === "api/v1/admin/databases" && r.method === "POST") return create();
    if (r.path === "api/v1/admin/databases") return json(DATABASES);
    if (r.path === "api/v1/admin/exclude") return json({ patterns: [], managed_by: null });
    return undefined;
  };
}

const footerButton = () => within(screen.getByRole("contentinfo")).getByRole("button");
const form = (name = "New Database") => screen.queryByRole("form", { name });
const nav = (name: string) => fireEvent.click(within(screen.getByRole("navigation", { name: "Settings categories" })).getByRole("button", { name }));
const type = async (label: string, value: string) => {
  await fireEvent.input(within(form()!).getByLabelText(label), { target: { value } });
  await settle();
};
async function open(route = server()) {
  const opened = await openSettings({ admin: true, category: "IndexedFolders", route });
  await fireEvent.click(screen.getByRole("button", { name: "New Database" }));
  await settle();
  return opened;
}
const posts = (requests: Request[]) => requests.filter((r) => r.method === "POST" && r.path === "api/v1/admin/databases");

describe.skipIf(!built)("the inline Server Database form is pending work", () => {
  it("is not pending while empty, is once something is typed, and not after Cancel", async () => {
    await open();
    expect(footerButton().textContent).toBe("Close");
    await type("Name", "photos");
    expect(footerButton().textContent).toBe("Save");
    await fireEvent.click(within(form()!).getByRole("button", { name: "Cancel" }));
    await settle();
    expect(footerButton().textContent).toBe("Close");
    expect(form()).toBeNull();
  });

  it("is not pending when an edit is only opened", async () => {
    await openSettings({ admin: true, category: "IndexedFolders", route: server() });
    await fireEvent.click(screen.getByRole("button", { name: "Edit docs" }));
    await settle();
    expect(footerButton().textContent).toBe("Close");
  });

  it("is submitted by the footer's Save, a typed exclusion with it, and the window closes", async () => {
    const { requests, back } = await open();
    await type("Name", "photos");
    await type("Scan path", "/srv/photos");
    await type("Exclude a pattern", "*.raw");
    await fireEvent.click(footerButton());
    await settle();
    expect(posts(requests)).toHaveLength(1);
    expect(posts(requests)[0]!.body.roots[0].exclude).toEqual(["*.raw"]);
    expect(back).toHaveBeenCalledOnce();
  });

  it("stays with its error when the Server refuses the footer's Save", async () => {
    const { back } = await open(server(() => json({ code: "invalid", args: { errors: [{ field: "roots[0].scan_path", problem: "must be absolute" }] } }, 400)));
    await type("Name", "photos");
    await type("Scan path", "photos");
    await fireEvent.click(footerButton());
    await settle();
    expect(within(form()!).getByText("must be absolute")).toBeTruthy();
    expect((within(form()!).getByLabelText("Name") as HTMLInputElement).value).toBe("photos");
    expect(back).not.toHaveBeenCalled();
    expect(footerButton().textContent).toBe("Save");
  });

  it("is kept, with what was typed, while another category is open", async () => {
    await open();
    await type("Name", "photos");
    await nav("General");
    await settle();
    expect(footerButton().textContent).toBe("Save");
    await nav("Indexed folders");
    await settle();
    expect((within(form()!).getByLabelText("Name") as HTMLInputElement).value).toBe("photos");
  });

  it("is named by the close question, and closed by Discard", async () => {
    const { requests, back } = await open();
    await type("Name", "photos");
    await fireEvent.keyDown(within(form()!).getByLabelText("Name"), { key: "Escape" });
    await settle();
    const question = screen.getByRole("alertdialog");
    expect(question.textContent).toContain("The Database form for");
    await fireEvent.click(within(question).getByRole("button", { name: "Discard" }));
    await settle();
    expect(back).toHaveBeenCalledOnce();
    expect(form()).toBeNull();
    expect(posts(requests)).toHaveLength(0);
  });
});

/** A Server with one User and no rules; a rule is added with `add`. */
function rules(add: () => ReturnType<Route> = () => json({}, 201)): Route {
  return (r: Request) => {
    if (r.path === "api/v1/users") return json([{ name: "alice", is_admin: false, disabled: false, managed: {} }]);
    if (r.path === "api/v1/databases") return json([{ name: "docs" }]);
    if (r.path === "api/v1/users/alice/rules" && r.method === "GET") return json([]);
    if (r.path === "api/v1/users/alice/rules" && r.method === "POST") return add();
    return server()(r);
  };
}

describe.skipIf(!built)("the inline Access rule form is pending work", () => {
  const subtree = () => screen.getByLabelText("Subtree") as HTMLInputElement;
  async function chooseAlice(route = rules()) {
    const opened = await openSettings({ admin: true, category: "Server", route });
    const who = screen.getByLabelText("User") as HTMLSelectElement;
    await fireEvent.change(who, { target: { value: [...who.options].find((o) => o.textContent === "alice")!.value } });
    await waitFor(() => expect(subtree()).toBeTruthy());
    await settle();
    return opened;
  }

  it("is pending once a Subtree is typed, and submitted by the footer's Save", async () => {
    const { requests, back } = await chooseAlice();
    expect(footerButton().textContent).toBe("Close");
    await fireEvent.input(subtree(), { target: { value: "/srv/docs/a" } });
    await settle();
    expect(footerButton().textContent).toBe("Save");
    await fireEvent.click(footerButton());
    await settle();
    expect(requests.filter((r) => r.method === "POST" && r.path === "api/v1/users/alice/rules")).toHaveLength(1);
    expect(back).toHaveBeenCalledOnce();
  });

  it("is emptied by the model when its rule was added while another answer keeps the window open", async () => {
    await chooseAlice();
    await fireEvent.input(subtree(), { target: { value: "/srv/docs/a" } });
    await settle();
    await fireEvent.click(screen.getByRole("button", { name: "Add rule" }));
    await settle();
    expect(subtree().value).toBe("");
    expect(footerButton().textContent).toBe("Close");
  });

  it("is a new rule once the edited one is gone, so that Save replaces nothing", async () => {
    let listed = [{ id: 3, database: "docs", path: "/srv/docs/x", effect: "allow", permission: "metadata" }];
    const base = rules();
    const { requests } = await chooseAlice((r: Request) => {
      if (r.path === "api/v1/users/alice/rules" && r.method === "GET") return json(listed);
      if (r.path === "api/v1/users/alice/rules/3" && r.method === "DELETE") {
        listed = [];
        return { status: 204 };
      }
      return base(r);
    });
    const list = screen.getByRole("list", { name: "Rules" });
    await fireEvent.click(within(list).getByRole("button", { name: "Edit" }));
    await fireEvent.change(screen.getByLabelText("Permission"), { target: { value: "Content" } });
    await fireEvent.click(within(list).getByRole("button", { name: "Remove" }));
    await settle();
    expect(screen.getByRole("button", { name: "Add rule" })).toBeTruthy();
    await fireEvent.click(footerButton());
    await settle();
    expect(requests.filter((r) => r.method === "PUT")).toEqual([]);
    expect(requests.filter((r) => r.method === "POST" && r.path === "api/v1/users/alice/rules")).toHaveLength(1);
  });

  it("is kept while another category is open", async () => {
    await chooseAlice();
    await fireEvent.input(subtree(), { target: { value: "/srv/docs/a" } });
    await settle();
    await nav("General");
    await settle();
    await nav("Server");
    await settle();
    expect(subtree().value).toBe("/srv/docs/a");
    expect(footerButton().textContent).toBe("Save");
  });
});
