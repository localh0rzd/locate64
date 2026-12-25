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

  it.each([["Effect", "Deny"], ["Permission", "Content"]])("is pending once its %s is chosen, and empty again after the rule was added", async (label, value) => {
    const { requests } = await chooseAlice();
    const choice = () => screen.getByLabelText(label) as HTMLSelectElement;
    const first = choice().value;
    expect(footerButton().textContent).toBe("Close");
    await fireEvent.change(choice(), { target: { value } });
    await settle();
    expect(footerButton().textContent).toBe("Save");
    await fireEvent.click(screen.getByRole("button", { name: "Add rule" }));
    await settle();
    expect(requests.filter((r) => r.method === "POST" && r.path === "api/v1/users/alice/rules")).toHaveLength(1);
    expect(choice().value).toBe(first);
    expect(footerButton().textContent).toBe("Close");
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

const withRules = (name: string) => ({ ...DATABASES[0]!, name, remap_suggestions: [{ from: `/srv/${name}`, to: `/mnt/${name}` }] });

/** A Server with two Databases that have suggested Remap rules; a change of one is answered with `put`. */
function suggestions(put: () => ReturnType<Route> = () => ({ status: 204 })): Route {
  const listed = [withRules("docs"), withRules("media")];
  return (r: Request) => {
    const of = /^api\/v1\/admin\/databases\/(\w+)\/remap-suggestions$/.exec(r.path)?.[1];
    if (of && r.method === "PUT") return put();
    if (r.path === "api/v1/admin/databases") return json(listed);
    return server()(r);
  };
}

describe.skipIf(!built)("the suggested Remap rules editor is pending work", () => {
  const editor = (name = "docs") => screen.getByRole("list", { name: `Suggested Remap rules of ${name}` }).closest("details")!;
  const target = (name = "docs") => within(editor(name)).getByLabelText("Suggested target") as HTMLInputElement;
  const retype = async (value: string, name = "docs") => {
    await fireEvent.input(target(name), { target: { value } });
    await settle();
  };
  const open = (route = suggestions()) => openSettings({ admin: true, category: "IndexedFolders", route });
  const puts = (requests: Request[]) => requests.filter((r) => r.method === "PUT" && r.path.endsWith("remap-suggestions"));

  it("is pending once something is typed, and not once it is the stored rules again", async () => {
    await open();
    expect(footerButton().textContent).toBe("Close");
    await retype("/media/docs");
    expect(footerButton().textContent).toBe("Save");
    await retype("/mnt/docs");
    expect(footerButton().textContent).toBe("Close");
  });

  it("is not pending with a rule added and not typed in, which stays", async () => {
    await open();
    await fireEvent.click(within(editor()).getByRole("button", { name: "Add rule" }));
    await settle();
    expect(footerButton().textContent).toBe("Close");
    expect(within(editor()).getAllByLabelText("Suggested target")).toHaveLength(2);
    await fireEvent.click(within(editor()).getAllByRole("button", { name: "Remove" })[0]!);
    await settle();
    expect(footerButton().textContent).toBe("Save");
  });

  it("is kept, for each Database, while another category is open", async () => {
    await open();
    await retype("/a");
    await retype("/b", "media");
    await nav("General");
    await settle();
    await nav("Indexed folders");
    await settle();
    expect([target().value, target("media").value]).toEqual(["/a", "/b"]);
    expect(editor().open).toBe(true);
  });

  it("is sent once by the footer's Save, and the window closes", async () => {
    const { requests, back } = await open();
    await retype("/media/docs");
    await fireEvent.click(footerButton());
    await settle();
    expect(puts(requests).map((r) => r.body)).toEqual([{ rules: [{ from: "/srv/docs", to: "/media/docs" }] }]);
    expect(back).toHaveBeenCalledOnce();
  });

  it("stays with its error when the Server refuses the footer's Save", async () => {
    const { back } = await open(suggestions(() => json({ code: "invalid_database", args: { errors: [{ field: "rules[0].to", problem: "not a path" }] } }, 400)));
    await retype("nowhere");
    await fireEvent.click(footerButton());
    await settle();
    // named by the rule, not by a row
    expect(screen.getByText("/srv/docs: not a path")).toBeTruthy();
    expect(target().value).toBe("nowhere");
    expect(back).not.toHaveBeenCalled();
    expect(footerButton().textContent).toBe("Save");
  });

  it("is named by the close question, and dropped by Discard", async () => {
    const { requests, back } = await open();
    await retype("/media/docs");
    await fireEvent.keyDown(target(), { key: "Escape" });
    await settle();
    const question = screen.getByRole("alertdialog");
    expect(question.textContent).toContain("The suggested Remap rules of docs on");
    await fireEvent.click(within(question).getByRole("button", { name: "Discard" }));
    await settle();
    expect(back).toHaveBeenCalledOnce();
    expect(target().value).toBe("/mnt/docs");
    expect(puts(requests)).toHaveLength(0);
  });
});

describe.skipIf(!built)("the suggested Remap rules editor: typing, refusals and other Admins", () => {
  const editor = (name = "docs") => screen.getByRole("list", { name: `Suggested Remap rules of ${name}` }).closest("details")!;
  const field = (label: string, name = "docs") => within(editor(name)).getAllByLabelText(label) as HTMLInputElement[];
  const retype = async (label: string, value: string, name = "docs", row = 0) => {
    await fireEvent.input(field(label, name)[row]!, { target: { value } });
    await settle();
  };
  const open = (route = suggestions()) => openSettings({ admin: true, category: "IndexedFolders", route });
  const puts = (requests: Request[]) => requests.filter((r) => r.method === "PUT" && r.path.endsWith("remap-suggestions"));

  it("is pending with only the Published path typed in", async () => {
    await open();
    await retype("Published path", "/elsewhere");
    expect(footerButton().textContent).toBe("Save");
  });

  it("keeps an added rule while another category is open", async () => {
    await open();
    await fireEvent.click(within(editor()).getByRole("button", { name: "Add rule" }));
    await settle();
    await nav("General");
    await settle();
    await nav("Indexed folders");
    await settle();
    expect(field("Suggested target").map((f) => f.value)).toEqual(["/mnt/docs", ""]);
  });

  it("sends both Databases edited, and closes", async () => {
    const { requests, back } = await open();
    await retype("Suggested target", "/a");
    await retype("Suggested target", "/b", "media");
    await fireEvent.click(footerButton());
    await settle();
    expect(puts(requests).map((r) => [r.path.split("/")[4], r.body.rules[0].to])).toEqual([["docs", "/a"], ["media", "/b"]]);
    expect(back).toHaveBeenCalledOnce();
  });

  it("shows why one Database was refused in its own editor, though the other was saved", async () => {
    const { requests, back } = await open();
    await retype("Suggested target", "");
    await retype("Suggested target", "/b", "media");
    await fireEvent.click(footerButton());
    await settle();
    expect(puts(requests)).toHaveLength(1);
    expect(back).not.toHaveBeenCalled();
    const alert = within(editor()).getByRole("alert");
    expect(alert.textContent).toContain("needs both a prefix and a target");
    const list = within(editor()).getByRole("list", { name: "Suggested Remap rules of docs" });
    expect(list.getAttribute("aria-describedby")).toBe(alert.id);
    // said once, not at every field
    expect(editor().querySelectorAll("input[aria-describedby]")).toHaveLength(0);
    expect(within(editor("media")).queryByRole("alert")).toBeNull();
    expect(screen.getAllByRole("alert")).toHaveLength(1);
  });

  it("opens a hand-closed editor again when its rules are refused again", async () => {
    await open();
    await retype("Suggested target", "");
    await fireEvent.click(footerButton());
    await settle();
    editor().open = false;
    await fireEvent.click(footerButton());
    await settle();
    expect(editor().open).toBe(true);
  });

  it("keeps the field being typed in where it is when a new list arrives", async () => {
    const rule = (from: string) => ({ from, to: `${from}-there` });
    const docs = (...rules: { from: string; to: string }[]) => [{ ...withRules("docs"), remap_suggestions: rules }];
    let listed = docs(rule("/one"), rule("/two"));
    const route: Route = (r) => (r.path === "api/v1/admin/databases" ? json(listed) : suggestions()(r));
    await open(route);
    await retype("Suggested target", "/mine", "docs", 1);
    const typing = field("Suggested target")[1]!;
    typing.focus();
    // the other Admin added one at the top and removed the one above
    listed = docs(rule("/new"), rule("/two"));
    await fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    await settle();
    expect(document.activeElement).toBe(typing);
    expect(typing.value).toBe("/mine");
    expect(field("Published path").map((f) => f.value)).toEqual(["/two", "/new"]);
  });

  it("shows what another Admin added under an edit, and sends both", async () => {
    let listed = [withRules("docs")];
    const theirs = { from: "/srv/other", to: "/mnt/other" };
    const route: Route = (r) => (r.path === "api/v1/admin/databases" ? json(listed) : suggestions()(r));
    const { requests } = await open(route);
    await retype("Suggested target", "/mine");
    listed = [{ ...withRules("docs"), remap_suggestions: [...withRules("docs").remap_suggestions, theirs] }];
    await fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    await settle();
    expect(field("Suggested target").map((f) => f.value)).toEqual(["/mine", "/mnt/other"]);
    await fireEvent.click(footerButton());
    await settle();
    expect(puts(requests).map((r) => r.body)).toEqual([{ rules: [{ from: "/srv/docs", to: "/mine" }, theirs] }]);
  });
});

describe.skipIf(!built)("the User forms are pending work", () => {
  const USERS = [
    { name: "root", is_admin: true, disabled: false, managed: {} },
    { name: "alice", is_admin: false, disabled: false, managed: {} },
  ];
  const users =
    (create: () => ReturnType<Route> = () => json({}, 201)): Route =>
    (r: Request) => {
      if (r.path === "api/v1/users" && r.method === "GET") return json(USERS);
      if (r.path === "api/v1/users" && r.method === "POST") return create();
      if (r.path === "api/v1/users/alice" && r.method === "PATCH") return { status: 204 };
      return server()(r);
    };
  const section = () => screen.getByRole("region", { name: "Users" });
  const field = (label: string) => within(section()).getByLabelText(label) as HTMLInputElement;
  const put = async (label: string, value: string) => {
    await fireEvent.input(field(label), { target: { value } });
    await settle();
  };
  const press = async (name: string, at = 0) => {
    await fireEvent.click(within(section()).getAllByRole("button", { name }).at(at)!);
    await settle();
  };
  const openUsers = (route = users()) => openSettings({ admin: true, category: "Server", route });
  const sent = (requests: Request[]) => requests.filter((r) => r.method === "POST" || r.method === "PATCH");

  it("keeps both forms' text while another category is shown, and the footer's Save sends them", async () => {
    const { requests, back } = await openUsers();
    await press("Reset password", 1); // alice's, below root's
    expect(footerButton().textContent).toBe("Close");
    await put("New password", "n3w");
    await put("New User name", "carol");
    await put("Password", "s3cret");
    expect(footerButton().textContent).toBe("Save");
    await nav("General");
    await settle();
    await nav("Server");
    await settle();
    expect([field("New User name").value, field("Password").value, field("New password").value]).toEqual(["carol", "s3cret", "n3w"]);
    await fireEvent.click(footerButton());
    await settle();
    expect(sent(requests).map((r) => r.body)).toEqual([{ name: "carol", password: "s3cret" }, { password: "n3w" }]);
    expect(back).toHaveBeenCalledOnce();
  });

  it("lists them in the close question without the passwords, and Discard drops them", async () => {
    const { requests, back } = await openUsers();
    await press("Reset password", 1); // alice's, below root's
    await put("New password", "hidden-1");
    await put("Password", "hidden-2");
    await fireEvent.keyDown(field("Password"), { key: "Escape" });
    await settle();
    const question = screen.getByRole("alertdialog");
    expect(question.textContent).toContain("The new User form for");
    expect(question.textContent).toContain("The new password for alice on");
    expect(question.textContent).not.toContain("hidden-");
    await fireEvent.click(within(question).getByRole("button", { name: "Discard" }));
    await settle();
    expect(back).toHaveBeenCalledOnce();
    expect(sent(requests)).toHaveLength(0);
    expect(field("Password").value).toBe("");
    expect(within(section()).queryByLabelText("New password")).toBeNull();
  });

  it("stays with the reason and the text when the footer's Save is refused", async () => {
    const { back } = await openUsers(users(() => json({ code: "user_exists" }, 409)));
    await put("New User name", "alice");
    await put("Password", "pw");
    await fireEvent.click(footerButton());
    await settle();
    expect(within(section()).getByRole("alert").textContent).toBe("A User with that name exists.");
    expect([field("New User name").value, field("Password").value]).toEqual(["alice", "pw"]);
    expect(back).not.toHaveBeenCalled();
    expect(footerButton().textContent).toBe("Save");
  });

  it("says at the reset form why the reset was refused, and keeps the password", async () => {
    const { back } = await openUsers((r) => (r.method === "PATCH" ? json({ code: "not_found" }, 404) : users()(r)));
    await press("Reset password", 1); // alice's, below root's
    await put("New password", "n3w");
    await fireEvent.click(footerButton());
    await settle();
    const row = screen.getByText("alice", { selector: "strong" }).closest("li")!;
    expect(within(row).getByRole("alert").textContent).toBe("The Server does not know that User.");
    expect(field("New password").value).toBe("n3w");
    expect(back).not.toHaveBeenCalled();
  });

  it("keeps the browser from filling in the new User's name", async () => {
    await openUsers();
    expect(field("New User name").autocomplete).toBe("off");
  });

  it("drops the typed password with Cancel", async () => {
    await openUsers();
    await press("Reset password", 1); // alice's, below root's
    await put("New password", "n3w");
    await press("Cancel");
    expect(footerButton().textContent).toBe("Close");
    await press("Reset password", 1); // alice's, below root's
    expect(field("New password").value).toBe("");
  });
});
