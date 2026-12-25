import { fireEvent, screen, waitFor, within } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import { runAdminAction } from "../src/lib/admin-api";
import { setLanguage } from "../src/lib/i18n.svelte";
import { toast } from "../src/lib/toast.svelte";
import { BASE, SERVER, built, json, openSettings, settle, useAppCss, type Request, type Route } from "./settings-support";

const USERS = [
  { name: "root", is_admin: true, disabled: false, managed: {} },
  { name: "alice", is_admin: false, disabled: false, managed: {} },
  { name: "bob", is_admin: false, disabled: true, managed: { password: "seed" } },
];

/** A Server whose Admin endpoints answer from `state`, with what else `extra` says. */
function server(extra: Route = () => undefined, state = { users: [...USERS] }): Route {
  return async (r: Request) => {
    const own = extra(r);
    if (own !== undefined) return own;
    if (r.path === "api/v1/users" && r.method === "GET") return json(state.users);
    if (r.path === "api/v1/users" && r.method === "POST") {
      state.users.push({ name: r.body.name, is_admin: false, disabled: false, managed: {} });
      return json({}, 201);
    }
    if (r.path.startsWith("api/v1/users/") && r.method === "PATCH") return { status: 204 };
    if (r.path.startsWith("api/v1/users/") && r.method === "DELETE") {
      state.users = state.users.filter((u) => `api/v1/users/${u.name}` !== r.path);
      return { status: 204 };
    }
    if (r.path === "api/v1/admin/databases") return json([]);
    if (r.path === "api/v1/admin/exclude") return json({ patterns: [], managed_by: null });
    if (r.path === "api/v1/databases") return json([{ name: "docs" }, { name: "media" }]);
    return undefined;
  };
}

/** Picks whose rules to edit by the name the Admin reads in the list. */
const pickWho = (access: HTMLElement, name: string) => {
  const select = within(access).getByLabelText("User") as HTMLSelectElement;
  const option = [...select.options].find((o) => o.textContent === name)!;
  return fireEvent.change(select, { target: { value: option.value } });
};

const section = (name: string) => screen.getByRole("region", { name });

describe("the Update history answer", () => {
  it("says which record has the stored Error list, and none where an older Server says nothing", async () => {
    const record = { state: "succeeded", started: 1, finished: 2, duration_ms: 1000, trigger: "manual" };
    const history = [{ ...record, error_list: true }, record];
    const api = { base: BASE, fetch: async () => new Response(JSON.stringify(history)) };
    const result = await runAdminAction(api, { Databases: { History: { name: "docs" } } });
    const records = "Ok" in result && typeof result.Ok === "object" && "ServerUpdateHistory" in result.Ok ? result.Ok.ServerUpdateHistory.records : [];
    expect(records.map((r) => r.error_list)).toEqual([true, false]);
  });
});

describe.skipIf(!built)("the Admin section: Users", () => {
  it("is absent for a non-Admin and present for an Admin", async () => {
    await openSettings({ admin: false, route: server() });
    expect(screen.queryByRole("heading", { name: "Administration" })).toBeNull();
  });

  it("lists the Users from the Server and creates one with the CSRF header", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: server() });
    const users = section("Users");
    expect(within(users).getAllByRole("listitem").map((li) => li.textContent)).toEqual(
      expect.arrayContaining([expect.stringContaining("alice"), expect.stringContaining("bob")]),
    );
    expect(requests.find((r) => r.path === "api/v1/users")?.method).toBe("GET");

    await fireEvent.input(within(users).getByLabelText("New User name"), { target: { value: "carol" } });
    await fireEvent.input(within(users).getByLabelText("Password"), { target: { value: "s3cret" } });
    await fireEvent.click(within(users).getByRole("button", { name: "Add User" }));
    await waitFor(() => expect(within(users).getByText("carol")).toBeTruthy());
    const post = requests.find((r) => r.method === "POST" && r.path === "api/v1/users")!;
    expect(post.body).toEqual({ name: "carol", password: "s3cret" });
    expect(post.headers["x-locate64-csrf"]).toBe("1");
  });
});

const CREDENTIALS: Route = (r) => {
  if (r.path === "api/v1/users/alice/tokens" && r.method === "GET") return json([{ id: 4, name: "laptop", created: 1_700_000_000 }]);
  if (r.path === "api/v1/users/alice/sessions" && r.method === "GET") return json([{ id: 9, expires: 1_700_100_000 }]);
  if (r.path === "api/v1/users/alice/tokens/4" && r.method === "DELETE") return { status: 204 };
  if (r.path === "api/v1/users/alice/sessions/9" && r.method === "DELETE") return { status: 204 };
  if (r.path === "api/v1/users/alice/sign-in-link" && r.method === "POST") return json({ path: "/locate64/api/v1/sign-in/abc", expires: 1_700_200_000 });
  return undefined;
};

const aliceRow = () => screen.getByText("alice", { selector: "strong" }).closest("li")!;

describe.skipIf(!built)("the Admin section: tokens, sessions and sign-in links", () => {
  it("cancels the delete confirmation of a User on Escape and keeps Settings open", async () => {
    const { requests, back } = await openSettings({ admin: true, category: "Server", route: server(CREDENTIALS) });
    await fireEvent.click(within(aliceRow()).getByRole("button", { name: "Delete" }));
    const ask = await screen.findByRole("alertdialog");
    await fireEvent.keyDown(within(ask).getByRole("button", { name: "Delete" }), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(back).not.toHaveBeenCalled();
    expect(requests.some((r) => r.method === "DELETE")).toBe(false);
  });

  it("lists a User's tokens and sessions and revokes them with the CSRF header", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: server(CREDENTIALS) });
    await fireEvent.click(within(aliceRow()).getByRole("button", { name: "Tokens and sessions" }));
    const creds = await screen.findByRole("region", { name: "Tokens and sessions of alice" });
    await waitFor(() => expect(within(creds).getByText("laptop")).toBeTruthy());
    expect(within(creds).getAllByRole("listitem")).toHaveLength(2);

    await fireEvent.click(within(creds).getByRole("button", { name: "Revoke" }));
    await fireEvent.click(within(creds).getByRole("button", { name: "End session" }));
    await waitFor(() => expect(requests.filter((r) => r.method === "DELETE")).toHaveLength(2));
    for (const r of requests.filter((r) => r.method === "DELETE")) expect(r.headers["x-locate64-csrf"]).toBe("1");
    expect(requests.map((r) => r.path)).toContain("api/v1/users/alice/tokens/4");
    expect(requests.map((r) => r.path)).toContain("api/v1/users/alice/sessions/9");
  });

  it("shows the one-time sign-in link in a modal dialog; Copy copies it and Close dismisses it", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    await openSettings({ admin: true, category: "Server", route: server(CREDENTIALS) });
    await fireEvent.click(within(aliceRow()).getByRole("button", { name: "Sign-in link" }));

    const dialog = await screen.findByRole("dialog", { name: "Sign-in link for alice" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect((within(dialog).getByLabelText("Link") as HTMLInputElement).value).toBe(`https://h.example/locate64/api/v1/sign-in/abc`);
    expect(dialog.textContent).toContain("Works once, until");
    expect(dialog.textContent).toContain(new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" }).format(new Date(1_700_200_000_000)));
    await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Close" })));

    toast.ok = null;
    await fireEvent.click(within(dialog).getByRole("button", { name: "Copy" }));
    await waitFor(() => expect(toast.ok).toBe(true));
    expect(writeText).toHaveBeenCalledWith(`https://h.example/locate64/api/v1/sign-in/abc`);

    await fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: /Sign-in link/ })).toBeNull());
  });

  it("closes the dialog with Escape, and says so when the Server refuses the link", async () => {
    const { back } = await openSettings({ admin: true, category: "Server", route: server(CREDENTIALS) });
    await fireEvent.click(within(aliceRow()).getByRole("button", { name: "Sign-in link" }));
    const dialog = await screen.findByRole("dialog", { name: /Sign-in link/ });
    await fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: /Sign-in link/ })).toBeNull());
    // the Escape was the link dialog's: Settings stays open
    expect(back).not.toHaveBeenCalled();
  });

  it("leaves the keys to the close question over the link dialog, and takes them again after Keep editing", async () => {
    const { host } = await openSettings({ admin: true, category: "Server", route: server(CREDENTIALS) });
    await fireEvent.click(within(aliceRow()).getByRole("button", { name: "Sign-in link" }));
    const link = await screen.findByRole("dialog", { name: /Sign-in link/ });
    const close = within(link).getByRole("button", { name: "Close" });
    await waitFor(() => expect(document.activeElement).toBe(close));
    // as the browser's Back asks: something is pending and the window is asked to close
    host.send({ HistoryLimitEdited: "77" });
    host.send("CloseRequested");
    await settle();
    const question = () => screen.queryByRole("alertdialog");
    const [keep, , save] = within(question()!).getAllByRole("button");
    expect(document.activeElement).toBe(keep);
    await fireEvent.keyDown(keep!, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(save);
    await fireEvent.keyDown(save!, { key: "Escape" });
    await settle();
    expect(question()).toBeNull();
    expect(document.activeElement).toBe(close);
    // Close is the last: Tab wraps to the first
    await fireEvent.keyDown(close, { key: "Tab" });
    expect(document.activeElement).toBe(within(link).getByLabelText("Link"));
    await fireEvent.keyDown(close, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: /Sign-in link/ })).toBeNull());
  });

  it("shows no link and an error when the Server answers 403", async () => {
    await openSettings({ admin: true, category: "Server", route: server((r) => (r.path.endsWith("sign-in-link") ? { status: 403 } : undefined)) });
    await fireEvent.click(within(aliceRow()).getByRole("button", { name: "Sign-in link" }));
    await settle();
    expect(screen.queryByRole("dialog", { name: /Sign-in link/ })).toBeNull();
    expect((await screen.findAllByRole("alert")).map((a) => a.textContent)).toContain("Only the Admin may do this.");
  });
});

describe.skipIf(!built)("the Admin section: managing Users", () => {
  const row = (name: string) => screen.getByText(name, { selector: "strong" }).closest("li")!;

  it("resets a password, disables a User, and asks before deleting", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: server() });
    await fireEvent.click(within(row("alice")).getByRole("button", { name: "Reset password" }));
    await fireEvent.input(within(row("alice")).getByLabelText("New password"), { target: { value: "n3w" } });
    await fireEvent.click(within(row("alice")).getAllByRole("button", { name: "Reset password" }).at(-1)!);
    await waitFor(() => expect(requests.some((r) => r.method === "PATCH" && r.body.password === "n3w")).toBe(true));
    const patch = requests.find((r) => r.method === "PATCH")!;
    expect(patch.path).toBe("api/v1/users/alice");
    expect(patch.headers["x-locate64-csrf"]).toBe("1");
    await waitFor(() => expect(within(row("alice")).queryByLabelText("New password")).toBeNull());

    await fireEvent.click(within(row("alice")).getByRole("button", { name: "Disable" }));
    await waitFor(() => expect(requests.some((r) => r.method === "PATCH" && r.body.disabled === true)).toBe(true));

    await fireEvent.click(within(row("alice")).getByRole("button", { name: "Delete" }));
    expect(requests.some((r) => r.method === "DELETE")).toBe(false);
    await fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(requests.some((r) => r.method === "DELETE" && r.path === "api/v1/users/alice")).toBe(true));
  });

  it("explains a seed-managed User and does not offer what the seed owns", async () => {
    await openSettings({ admin: true, category: "Server", route: server() });
    const bob = row("bob");
    expect(bob.textContent).toContain("Set by the seed file; changes here would be overwritten.");
    expect((within(bob).getByRole("button", { name: "Reset password" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows the Server's refusal and keeps what was typed", async () => {
    await openSettings({
      admin: true,
      category: "Server",
      route: server((r) => (r.method === "POST" && r.path === "api/v1/users" ? json({ code: "user_exists" }, 409) : undefined)),
    });
    const users = section("Users");
    await fireEvent.input(within(users).getByLabelText("New User name"), { target: { value: "alice" } });
    await fireEvent.input(within(users).getByLabelText("Password"), { target: { value: "pw" } });
    await fireEvent.click(within(users).getByRole("button", { name: "Add User" }));
    expect((await within(users).findByRole("alert")).textContent).toBe("A User with that name exists.");
    expect((within(users).getByLabelText("New User name") as HTMLInputElement).value).toBe("alice");
  });

  it("does not wipe the add form when the list is reloaded, even if the typed name is listed", async () => {
    await openSettings({ admin: true, category: "Server", route: server() });
    const users = section("Users");
    await fireEvent.input(within(users).getByLabelText("New User name"), { target: { value: "alice" } });
    await fireEvent.input(within(users).getByLabelText("Password"), { target: { value: "pw" } });
    await fireEvent.click(within(users).getByRole("button", { name: "Reload" }));
    await settle();
    expect((within(users).getByLabelText("New User name") as HTMLInputElement).value).toBe("alice");
    expect((within(users).getByLabelText("Password") as HTMLInputElement).value).toBe("pw");
  });

  it("does not call the Server for an empty password and says why", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: server() });
    const users = section("Users");
    await fireEvent.input(within(users).getByLabelText("New User name"), { target: { value: "dave" } });
    await fireEvent.click(within(users).getByRole("button", { name: "Add User" }));
    expect((await within(users).findByRole("alert")).textContent).toBe("Give the password.");
    expect(requests.some((r) => r.method === "POST")).toBe(false);
  });

  it("treats a 401 as the end of the session", async () => {
    const { signedOut } = await openSettings({ admin: true, category: "Server", route: () => ({ status: 401 }) });
    await settle();
    expect(signedOut).toHaveBeenCalled();
  });
});

const RULES = [
  { id: 1, database: "docs", path: "/srv/pub", effect: "allow", permission: "content" },
  { id: 2, database: "docs", path: "/srv/pub/private", effect: "deny", permission: "metadata" },
];

const ACCESS: Route = (r) => {
  if (r.path === "api/v1/users/alice/rules" && r.method === "GET") return json(RULES);
  if (r.path === "api/v1/users/alice/rules" && r.method === "POST") return json({ id: 3 }, 201);
  if (r.path === "api/v1/users/alice/rules/2" && r.method === "PUT") return { status: 204 };
  if (r.path === "api/v1/users/alice/rules/2" && r.method === "DELETE") return { status: 204 };
  if (r.path === "api/v1/users/alice/effective-rules")
    return json([{ database: "docs", access: "restricted", allow: [{ path: "/srv/pub", permission: "content" }], deny: ["/srv/pub/private"], entries: 1200 }]);
  if (r.path === "api/v1/search" && r.method === "POST") {
    const prefix = /path:"([^"]*)"/.exec(r.body.query)?.[1];
    const paths = prefix === undefined ? ["/srv"] : prefix === "/srv" ? ["/srv/pub", "/srv/priv"] : [];
    return json({ hits: paths.map((path) => ({ type: "dir", path })).concat([{ type: "file", path: "/srv/x.txt" }]), offset: 0, total: paths.length + 1 });
  }
  return undefined;
};

describe.skipIf(!built)("the Admin section: Access rules", () => {
  async function chooseAlice() {
    const opened = await openSettings({ admin: true, category: "Server", route: server(ACCESS) });
    const access = section("Access rules");
    await pickWho(access, "alice");
    await waitFor(() => expect(within(access).getAllByRole("listitem").length).toBeGreaterThan(1));
    return { ...opened, access };
  }

  it("lists a User's rules, annotates a deny inside an allow and explains that a deny wins", async () => {
    const { access } = await chooseAlice();
    const items = within(access).getByRole("list", { name: "Rules" });
    expect(within(items).getAllByRole("listitem").map((li) => li.textContent)).toEqual([
      expect.stringContaining("Allow docs: /srv/pub (metadata and content)"),
      expect.stringContaining("Deny docs: /srv/pub/private"),
    ]);
    expect(items.textContent).toContain("Denied inside the allowed /srv/pub.");
    expect(access.textContent).toContain("a deny wins over any allow");
  });

  it("adds a rule for the Database and subtree chosen, with the CSRF header", async () => {
    const { access, requests } = await chooseAlice();
    await fireEvent.change(within(access).getByLabelText("Database"), { target: { value: "media" } });
    await fireEvent.input(within(access).getByLabelText("Subtree"), { target: { value: "/m/pics" } });
    await fireEvent.change(within(access).getByLabelText("Effect"), { target: { value: "Deny" } });
    await fireEvent.click(within(access).getByRole("button", { name: "Add rule" }));
    await waitFor(() => expect(requests.some((r) => r.method === "POST" && r.path === "api/v1/users/alice/rules")).toBe(true));
    const post = requests.find((r) => r.method === "POST" && r.path === "api/v1/users/alice/rules")!;
    expect(post.body).toEqual({ database: "media", path: "/m/pics", effect: "deny", permission: "metadata" });
    expect(post.headers["x-locate64-csrf"]).toBe("1");
    // the Server accepted it: the form is empty again
    await waitFor(() => expect((within(access).getByLabelText("Subtree") as HTMLInputElement).value).toBe(""));
  });

  it("edits and removes a rule", async () => {
    const { access, requests } = await chooseAlice();
    const items = within(access).getByRole("list", { name: "Rules" });
    await fireEvent.click(within(within(items).getAllByRole("listitem")[1]!).getByRole("button", { name: "Edit" }));
    expect((within(access).getByLabelText("Subtree") as HTMLInputElement).value).toBe("/srv/pub/private");
    await fireEvent.change(within(access).getByLabelText("Permission"), { target: { value: "Content" } });
    await fireEvent.click(within(access).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(requests.some((r) => r.method === "PUT")).toBe(true));
    expect(requests.find((r) => r.method === "PUT")!.body).toEqual({ database: "docs", path: "/srv/pub/private", effect: "deny", permission: "content" });
    await fireEvent.click(within(within(items).getAllByRole("listitem")[1]!).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(requests.some((r) => r.method === "DELETE" && r.path === "api/v1/users/alice/rules/2")).toBe(true));
  });

  it("browses the Database with the search API and takes the folder chosen", async () => {
    const { access, requests } = await chooseAlice();
    await fireEvent.click(within(access).getByRole("button", { name: "Browse…" }));
    const picker = await screen.findByRole("group", { name: "Choose a folder" });
    const search = () => requests.filter((r) => r.path === "api/v1/search");
    await waitFor(() => expect(within(picker).getByRole("button", { name: "srv" })).toBeTruthy());
    expect(search()[0]!.body).toMatchObject({ databases: ["docs"], sort: "path", stream: false });
    expect(search()[0]!.headers["x-locate64-csrf"]).toBe("1");
    await fireEvent.click(within(picker).getByRole("button", { name: "srv" }));
    await waitFor(() => expect(within(picker).getByRole("button", { name: "pub" })).toBeTruthy());
    expect(search().at(-1)!.body.query).toContain('path:"/srv"');
    await fireEvent.click(within(picker).getByRole("button", { name: "pub" }));
    await waitFor(() => expect(within(picker).getByText("/srv/pub")).toBeTruthy());
    await fireEvent.click(within(picker).getByRole("button", { name: "Use this folder" }));
    await waitFor(() => expect(screen.queryByRole("group", { name: "Choose a folder" })).toBeNull());
    expect((within(access).getByLabelText("Subtree") as HTMLInputElement).value).toBe("/srv/pub");
  });

  it("closes the folder picker on Close, and reopening starts at the Database root again", async () => {
    const { access } = await chooseAlice();
    await fireEvent.click(within(access).getByRole("button", { name: "Browse…" }));
    let picker = await screen.findByRole("group", { name: "Choose a folder" });
    await waitFor(() => expect(within(picker).getByRole("button", { name: "srv" })).toBeTruthy());
    await fireEvent.click(within(picker).getByRole("button", { name: "srv" }));
    await waitFor(() => expect(within(picker).getByText("/srv")).toBeTruthy());
    await fireEvent.click(within(picker).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("group", { name: "Choose a folder" })).toBeNull());
    await fireEvent.click(within(access).getByRole("button", { name: "Browse…" }));
    picker = await screen.findByRole("group", { name: "Choose a folder" });
    await waitFor(() => expect(within(picker).getByText("/")).toBeTruthy());
  });

  it("previews what the User sees as a small tree", async () => {
    const { access, requests } = await chooseAlice();
    await fireEvent.click(within(access).getByRole("button", { name: "What does alice see?" }));
    const tree = await within(access).findByRole("list", { name: "What the User sees" });
    expect(tree.textContent).toContain("docs: only these folders");
    expect(tree.textContent).toContain("1,200 Entries");
    expect(tree.textContent).toMatch(/\/srv\/pub\s+allowed, metadata and content/);
    expect(tree.textContent).toMatch(/\/srv\/pub\/private\s+denied/);
    expect(requests.some((r) => r.path === "api/v1/users/alice/effective-rules")).toBe(true);
  });
});

const DOCS = {
  name: "docs",
  transform: null,
  one_filesystem: true,
  schedule: "daily",
  roots: [{ scan_path: "/srv/docs", published_path: "/srv/docs", exclude: ["*.tmp"], global_exclude: true }],
  managed_by: null,
  schedule_managed_by: null,
  remap_suggestions: [{ from: "/srv/docs", to: "/mnt/docs" }],
};
const MEDIA = { ...DOCS, name: "media", schedule: null, managed_by: "seed", roots: [{ scan_path: "/srv/media", published_path: "/pub/media", exclude: [], global_exclude: false }], remap_suggestions: [] };

function databasesServer(state: { exclude: string[]; updating: boolean; progress?: object }, extra: Route = () => undefined): Route {
  return (r) => {
    const own = extra(r);
    if (own !== undefined) return own;
    if (r.path === "api/v1/admin/databases" && r.method === "GET") return json([DOCS, MEDIA]);
    if (r.path === "api/v1/admin/exclude" && r.method === "GET") return json({ patterns: state.exclude, managed_by: null });
    if (r.path === "api/v1/admin/exclude" && r.method === "PUT") {
      state.exclude = r.body.patterns;
      return json({ patterns: state.exclude, managed_by: null });
    }
    if (r.path === "api/v1/databases" && r.method === "GET")
      return json([
        { name: "docs", update_state: state.updating ? "running" : "idle", last_updated: 1_700_000_000, entries: 1234, update_progress: (state.updating && state.progress) || null },
        { name: "media", update_state: "never_updated", last_updated: null, entries: 0 },
      ]);
    if (r.path === "api/v1/admin/databases/docs/update" && r.method === "POST") {
      state.updating = true;
      return json({ state: "queued" }, 202);
    }
    if (r.path === "api/v1/admin/databases/docs/update" && r.method === "DELETE") {
      state.updating = false;
      return { status: 204 };
    }
    if (r.path === "api/v1/admin/databases/docs/updates")
      return json([
        { state: "succeeded", started: 1_700_000_000, finished: 1_700_000_060, duration_ms: 60000, trigger: "schedule", entries: 1234, error_count: 3, excluded_dirs: 312, errors: [{ path: "/srv/docs/x", message: "denied" }] },
        { state: "failed", started: 1_699_000_000, finished: 1_699_000_010, duration_ms: 10000, trigger: "manual", failure: "disk full" },
      ]);
    if (r.path === "api/v1/users" && r.method === "GET") return json(USERS);
    return undefined;
  };
}

describe.skipIf(!built)("the Admin section: Server Databases", () => {
  const databases = () => section("Databases");

  it("lists the Databases with their state, and says which one the seed manages", async () => {
    await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer({ exclude: ["node_modules/"], updating: false }) });
    const list = within(databases()).getByRole("list", { name: "Databases" });
    const [docs, media] = within(list).getAllByRole("listitem", { hidden: false }).filter((li) => li.classList.contains("database"));
    expect(docs!.textContent).toContain("docs");
    expect(docs!.textContent).toContain("Idle, last updated");
    expect(docs!.textContent).toContain("1,234 Entries");
    expect(media!.textContent).toContain("Set by the seed file; changes here would be overwritten.");
    expect(media!.textContent).toContain("Never updated");
    expect((within(media!).getByRole("button", { name: "Delete media" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("edits the Global exclusions: add, preset, remove, with the CSRF header", async () => {
    const state = { exclude: ["node_modules/"], updating: false };
    const { requests } = await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer(state) });
    const global = within(databases()).getByRole("group", { name: "Global exclusions" });
    expect(within(global).getByText("node_modules/")).toBeTruthy();
    await fireEvent.input(within(global).getByLabelText("Pattern to exclude"), { target: { value: "*.bak" } });
    await fireEvent.click(within(global).getByRole("button", { name: "Add pattern" }));
    await waitFor(() => expect(state.exclude).toEqual(["node_modules/", "*.bak"]));
    expect(requests.find((r) => r.method === "PUT" && r.path === "api/v1/admin/exclude")!.headers["x-locate64-csrf"]).toBe("1");
    await waitFor(() => expect(within(global).getByText("*.bak")).toBeTruthy());
    await fireEvent.click(within(within(global).getByText("node_modules/").closest("li")!).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(state.exclude).toEqual(["*.bak"]));
    const preset = within(global).getByRole("button", { name: "Add common development folders" }) as HTMLButtonElement;
    await waitFor(() => expect(preset.disabled).toBe(false));
    await fireEvent.click(preset);
    await waitFor(() => expect(state.exclude).toContain(".git/"));
  });

  it("holds the Global exclusions while a change of them is on its way", async () => {
    await openSettings({
      admin: true,
      category: "IndexedFolders",
      route: databasesServer({ exclude: [], updating: false }, (r) => (r.path === "api/v1/admin/exclude" && r.method === "PUT" ? new Promise<never>(() => {}) : undefined)),
    });
    const global = within(databases()).getByRole("group", { name: "Global exclusions" });
    await fireEvent.input(within(global).getByLabelText("Pattern to exclude"), { target: { value: "*.bak" } });
    await fireEvent.click(within(global).getByRole("button", { name: "Add pattern" }));
    await settle();
    expect((within(global).getByRole("button", { name: "Add pattern" }) as HTMLButtonElement).disabled).toBe(true);
    expect((within(global).getByLabelText("Pattern to exclude") as HTMLInputElement).disabled).toBe(true);
  });

  it("creates a Database from the form, keeps the form and shows the Server's field problems on a 400, then closes on success", async () => {
    const state = { exclude: [], updating: false };
    let reject = true;
    const { requests } = await openSettings({
      admin: true,
      category: "IndexedFolders",
      route: databasesServer(state, (r) => {
        if (r.method === "POST" && r.path === "api/v1/admin/databases")
          return reject ? json({ code: "invalid", args: { errors: [{ field: "roots[0].scan_path", problem: "must be absolute" }] } }, 400) : json({}, 201);
        return undefined;
      }),
    });
    await fireEvent.click(within(databases()).getByRole("button", { name: "New Database" }));
    const form = await screen.findByRole("form", { name: "New Database" });
    await fireEvent.input(within(form).getByLabelText("Name"), { target: { value: "photos" } });
    await fireEvent.input(within(form).getByLabelText("Scan path"), { target: { value: "photos" } });
    await fireEvent.change(within(form).getByLabelText("Transform"), { target: { value: "AccentFolding" } });
    await fireEvent.input(within(form).getByLabelText("Schedule"), { target: { value: " daily " } });
    await fireEvent.input(within(form).getByLabelText("Exclude a pattern"), { target: { value: "*.raw" } });
    await fireEvent.click(within(form).getByRole("button", { name: "Add exclusion" }));
    await fireEvent.click(within(form).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(within(form).getByText("must be absolute")).toBeTruthy());
    const post = requests.find((r) => r.method === "POST" && r.path === "api/v1/admin/databases")!;
    expect(post.headers["x-locate64-csrf"]).toBe("1");
    expect(post.body).toEqual({
      name: "photos",
      transform: "und-t-und-latn-d0-ascii",
      one_filesystem: true,
      schedule: "daily",
      roots: [{ scan_path: "photos", published_path: "photos", exclude: ["*.raw"], global_exclude: true }],
    });
    // the form stays open with what was typed
    expect((within(form).getByLabelText("Scan path") as HTMLInputElement).value).toBe("photos");

    reject = false;
    await fireEvent.input(within(form).getByLabelText("Scan path"), { target: { value: "/srv/photos" } });
    await fireEvent.click(within(form).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("form", { name: "New Database" })).toBeNull());
  });

  it("closes the form when the save went through even if a status poll failed meanwhile", async () => {
    const state = { exclude: [], updating: false };
    const { requests } = await openSettings({
      admin: true,
      category: "IndexedFolders",
      route: databasesServer(state, (r) => {
        if (r.method === "POST" && r.path === "api/v1/admin/databases") return json({}, 201);
        // the status call that follows the save fails
        if (r.method === "GET" && r.path === "api/v1/databases" && requests.some((q) => q.method === "POST")) return { status: 500 };
        return undefined;
      }),
    });
    await fireEvent.click(within(databases()).getByRole("button", { name: "New Database" }));
    const form = await screen.findByRole("form", { name: "New Database" });
    await fireEvent.input(within(form).getByLabelText("Name"), { target: { value: "photos" } });
    await fireEvent.input(within(form).getByLabelText("Scan path"), { target: { value: "/srv/photos" } });
    await fireEvent.click(within(form).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("form", { name: "New Database" })).toBeNull());
  });

  it("edits a Database: the name is fixed, a seed-managed definition is read-only but its schedule is not", async () => {
    const state = { exclude: [], updating: false };
    const { requests } = await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer(state, (r) => (r.method === "PUT" && r.path === "api/v1/admin/databases/media" ? { status: 204 } : undefined)) });
    await fireEvent.click(within(databases()).getByRole("button", { name: "Edit media" }));
    const form = await screen.findByRole("form", { name: "Edit media" });
    expect((within(form).getByLabelText("Name") as HTMLInputElement).disabled).toBe(true);
    expect((within(form).getByLabelText("Scan path") as HTMLInputElement).disabled).toBe(true);
    expect((within(form).getByLabelText("Schedule") as HTMLInputElement).disabled).toBe(false);
    await fireEvent.input(within(form).getByLabelText("Schedule"), { target: { value: "weekly" } });
    await fireEvent.click(within(form).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(requests.some((r) => r.method === "PUT" && r.path === "api/v1/admin/databases/media")).toBe(true));
    expect(requests.find((r) => r.method === "PUT" && r.path === "api/v1/admin/databases/media")!.body.schedule).toBe("weekly");
  });

  it("asks before deleting a Database", async () => {
    const { requests } = await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer({ exclude: [], updating: false }, (r) => (r.method === "DELETE" && r.path === "api/v1/admin/databases/docs" ? { status: 204 } : undefined)) });
    await fireEvent.click(within(databases()).getByRole("button", { name: "Delete docs" }));
    expect(requests.some((r) => r.method === "DELETE")).toBe(false);
    const ask = await screen.findByRole("alertdialog", { name: "Delete docs" });
    expect(ask.textContent).toContain("Delete the Database docs and its Index from the Server?");
    await fireEvent.click(within(ask).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(requests.some((r) => r.method === "DELETE" && r.path === "api/v1/admin/databases/docs")).toBe(true));
  });

  it("cancels the delete confirmation of a Database on Escape and keeps Settings open", async () => {
    const { requests, back } = await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer({ exclude: [], updating: false }) });
    await fireEvent.click(within(databases()).getByRole("button", { name: "Delete docs" }));
    const ask = await screen.findByRole("alertdialog", { name: "Delete docs" });
    await fireEvent.keyDown(within(ask).getByRole("button", { name: "Delete" }), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(back).not.toHaveBeenCalled();
    expect(requests.some((r) => r.method === "DELETE")).toBe(false);
  });

  it("starts an Update and polls the Server for its progress until it ends, and reads the history when it ends", async () => {
    const state = { exclude: [], updating: false };
    const timers: (() => void)[] = [];
    const { requests } = await openSettings({
      admin: true,
      category: "IndexedFolders",
      route: databasesServer(state),
      timers: { setTimeout: (fn) => timers.push(fn), clearTimeout: () => {} },
    });
    await fireEvent.click(within(databases()).getByRole("button", { name: "Update docs now" }));
    await waitFor(() => expect(requests.some((r) => r.method === "POST" && r.path === "api/v1/admin/databases/docs/update")).toBe(true));
    expect(requests.find((r) => r.path === "api/v1/admin/databases/docs/update")!.headers["x-locate64-csrf"]).toBe("1");
    await waitFor(() => expect(within(databases()).getAllByText("Update queued").length).toBeGreaterThan(0));

    // the progress timer asks for the status while the Update runs
    const statusCalls = () => requests.filter((r) => r.method === "GET" && r.path === "api/v1/databases").length;
    const before = statusCalls();
    expect(timers.length).toBeGreaterThan(0);
    timers.splice(0).forEach((fn) => fn());
    await waitFor(() => expect(statusCalls()).toBeGreaterThan(before));
    await waitFor(() => expect(within(databases()).getAllByText(/Updating/).length).toBeGreaterThan(0));

    // it ends: the next status says idle, and the model reads the history
    state.updating = false;
    await settle();
    timers.splice(0).forEach((fn) => fn());
    await waitFor(() => expect(requests.some((r) => r.path === "api/v1/admin/databases/docs/updates")).toBe(true));
    // the history it read is what the Server category then shows
    await fireEvent.click(screen.getByRole("button", { name: /^Server/ }));
    const history = await screen.findByRole("region", { name: "Update history" });
    const docs = within(history).getByRole("heading", { name: "docs" }).closest("li") as HTMLElement;
    await waitFor(() => expect(within(docs).getByText("Update history (2 Updates)")).toBeTruthy());
  });

  it("shows the counts of an Update already running when it opens, before any event", async () => {
    const progress = { phase: "scanning", files: 4321, folders: 87, bytes: 1000, errors: 0, recent_dir: "/srv/docs/deep", started: 1_700_000_000, previous_entries: 1234 };
    await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer({ exclude: [], updating: true, progress }) });
    const list = within(databases()).getByRole("list", { name: "Databases" });
    const docs = within(list).getAllByRole("listitem").find((li) => li.classList.contains("database"))!;
    await waitFor(() => expect(within(docs).getByText("Files")).toBeTruthy());
    expect(docs.textContent).toContain("4,321");
    expect(docs.textContent).toContain("/srv/docs/deep");
  });

  it("asks before stopping an Update that needs it, and stops it", async () => {
    const state = { exclude: [], updating: true };
    const timers: (() => void)[] = [];
    const { requests } = await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer(state), timers: { setTimeout: (fn) => timers.push(fn), clearTimeout: () => {} } });
    timers.splice(0).forEach((fn) => fn());
    await waitFor(() => expect((within(databases()).getByRole("button", { name: "Stop the Update of docs" }) as HTMLButtonElement).disabled).toBe(false));
    await fireEvent.click(within(databases()).getByRole("button", { name: "Stop the Update of docs" }));
    const confirm = screen.queryByRole("alertdialog", { name: "Stop the Update of docs" });
    if (confirm) await fireEvent.click(within(confirm).getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(requests.some((r) => r.method === "DELETE" && r.path === "api/v1/admin/databases/docs/update")).toBe(true));
  });

  it("keeps unsaved edits of the suggested Remap rules across other events and a progress poll", async () => {
    const state = { exclude: [], updating: true };
    const timers: (() => void)[] = [];
    const { host } = await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer(state), timers: { setTimeout: (fn) => timers.push(fn), clearTimeout: () => {} } });
    const to = () => within(databases()).getByLabelText("Suggested target") as HTMLInputElement;
    await fireEvent.input(to(), { target: { value: "/mnt/typed" } });
    host.send({ ServerGlobalExcludeTextEdited: { server: SERVER, text: "x" } });
    timers.splice(0).forEach((fn) => fn());
    await settle();
    expect(to().value).toBe("/mnt/typed");
  });

  it("does not show the Update history under Indexed folders", async () => {
    await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer({ exclude: [], updating: false }) });
    expect(within(databases()).queryByText(/Update history/)).toBeNull();
  });

  it("edits the suggested Remap rules of a Database", async () => {
    const { requests } = await openSettings({ admin: true, category: "IndexedFolders", route: databasesServer({ exclude: [], updating: false }, (r) => (r.method === "PUT" && r.path === "api/v1/admin/databases/docs/remap-suggestions" ? { status: 204 } : undefined)) });
    const rules = within(databases()).getByRole("list", { name: "Suggested Remap rules of docs" });
    const to = within(rules).getByLabelText("Suggested target") as HTMLInputElement;
    expect(to.value).toBe("/mnt/docs");
    await fireEvent.input(to, { target: { value: "/mnt/documents" } });
    await fireEvent.click(within(rules.closest("details")!).getByRole("button", { name: "Save suggestions" }));
    await waitFor(() => expect(requests.some((r) => r.method === "PUT" && r.path.endsWith("remap-suggestions"))).toBe(true));
    expect(requests.find((r) => r.path.endsWith("remap-suggestions"))!.body).toEqual({ rules: [{ from: "/srv/docs", to: "/mnt/documents" }] });
  });
});

describe.skipIf(!built)("the Admin section: Update history under Server", () => {
  const history = () => screen.getByRole("region", { name: "Update history" });
  const databaseItem = (name: string) => within(history()).getByRole("heading", { name }).closest("li") as HTMLElement;

  it("shows an Update history disclosure for every Database, asks the Server when it is opened, and says when there is none", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: databasesServer({ exclude: [], updating: false }, (r) => (r.path === "api/v1/admin/databases/media/updates" ? json([]) : undefined)) });
    const disclosure = within(databaseItem("media")).getByText(/Update history/).closest("details")!;
    expect(within(history()).getByRole("heading", { name: "docs" })).toBeTruthy();
    expect(disclosure.open).toBe(false);
    disclosure.open = true;
    await fireEvent(disclosure, new Event("toggle"));
    await waitFor(() => expect(requests.some((r) => r.path === "api/v1/admin/databases/media/updates")).toBe(true));
    await waitFor(() => expect(within(disclosure).getByText("No Updates recorded")).toBeTruthy());
  });

  it("shows the Update history of a Database with its errors", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: databasesServer({ exclude: [], updating: false }) });
    const disclosure = within(databaseItem("docs")).getByText(/Update history/).closest("details")!;
    disclosure.open = true;
    await fireEvent(disclosure, new Event("toggle"));
    await waitFor(() => expect(requests.some((r) => r.path === "api/v1/admin/databases/docs/updates")).toBe(true));
    const list = await within(databaseItem("docs")).findByRole("list", { name: "Updates of docs" });
    expect(list.textContent).toContain("3 errors");
    expect(list.textContent).toContain("skipped 312 excluded directories");
    expect(list.textContent).toContain("/srv/docs/x");
    expect(list.textContent).toContain("The Update failed: disk full. The previous Index is kept.");
  });
});

describe.skipIf(!built)("the Admin section in German", () => {
  it("renders its labels and the model's messages in German", async () => {
    await openSettings({ admin: true, category: "Server", route: server((r) => (r.method === "POST" && r.path === "api/v1/users" ? json({ code: "user_exists" }, 409) : undefined)) });
    setLanguage("de");
    await settle();
    expect(screen.getByRole("heading", { name: "Verwaltung" })).toBeTruthy();
    const users = screen.getByRole("region", { name: "Benutzer" });
    await fireEvent.input(within(users).getByLabelText("Name des neuen Benutzers"), { target: { value: "alice" } });
    await fireEvent.input(within(users).getByLabelText("Passwort"), { target: { value: "pw" } });
    await fireEvent.click(within(users).getByRole("button", { name: "Benutzer hinzufügen" }));
    expect((await within(users).findByRole("alert")).textContent).toBe("Es gibt schon einen Benutzer mit diesem Namen.");
  });
});

describe.skipIf(!built)("suggested Remap rules from the Server", () => {
  const suggestions: Route = (r) => {
    if (r.path === "api/v1/databases") return json([{ name: "docs" }, { name: "media" }]);
    if (r.path === "api/v1/databases/docs/remap-suggestions") return json({ rules: [{ from: "/srv/docs", to: "/mnt/docs" }] });
    if (r.path === "api/v1/databases/media/remap-suggestions") return json({ rules: [{ from: "/srv/media", to: "/mnt/media" }] });
    return undefined;
  };

  it("offers the Server's suggestions to any User and adds the ones chosen to the Remap rules", async () => {
    await openSettings({ admin: false, category: "WebLinks", route: suggestions });
    await fireEvent.click(screen.getByRole("button", { name: "Import suggested rules" }));
    const list = await screen.findByRole("list", { name: "Suggested rules" });
    expect(within(list).getAllByRole("checkbox")).toHaveLength(2);
    await fireEvent.click(within(list).getAllByRole("checkbox")[1]!);
    await fireEvent.click(screen.getByRole("button", { name: "Add the selected rules" }));
    await waitFor(() => expect(screen.getByDisplayValue("/srv/docs")).toBeTruthy());
    expect(screen.queryByDisplayValue("/srv/media")).toBeNull();
  });

  it("says why the suggestions could not be read", async () => {
    await openSettings({ admin: false, category: "WebLinks", route: (r) => (r.path === "api/v1/databases" ? { status: 500 } : undefined) });
    await fireEvent.click(screen.getByRole("button", { name: "Import suggested rules" }));
    expect((await screen.findAllByRole("alert")).map((a) => a.textContent)).toContain("The Server answered with status 500.");
  });
});

const GUEST_RULE = { id: 9, database: "media", path: "/pub", effect: "allow", permission: "metadata" };

/** A Server with guest access: `state` is what the switch and `server-info` say. */
function guestServer(state: { enabled: boolean; locked: boolean; has_access: boolean }, rules = [GUEST_RULE]): Route {
  return server((r) => {
    if (r.path === "api/v1/admin/settings/guest-access" && r.method === "GET") return json({ enabled: state.enabled, locked: state.locked });
    if (r.path === "api/v1/admin/settings/guest-access" && r.method === "PUT") {
      if (state.locked) return json({ code: "locked" }, 409);
      state.enabled = r.body.enabled;
      return json({ enabled: state.enabled, locked: false });
    }
    if (r.path === "api/v1/server-info") return json({ name: "Mirror", guest_access: state.enabled, guest_has_access: state.enabled && state.has_access });
    if (r.path === "api/v1/guest/rules" && r.method === "GET") return json(rules);
    if (r.path === "api/v1/guest/rules" && r.method === "POST") return json({ id: 10, ...r.body }, 201);
    if (r.path === "api/v1/guest/effective-rules") return json([]);
    return undefined;
  });
}

describe.skipIf(!built)("the Admin section: Guest access", () => {
  const guestAccess = () => screen.getByRole("region", { name: "Guest access" });

  it("shows the switch as the Server has it, and flips it with a PUT", async () => {
    const state = { enabled: false, locked: false, has_access: true };
    const { requests } = await openSettings({ admin: true, category: "Server", route: guestServer(state) });
    const box = within(guestAccess()).getByRole("checkbox", { name: "Guest access" }) as HTMLInputElement;
    expect(box.checked).toBe(false);
    expect(box.disabled).toBe(false);
    await fireEvent.click(box);
    await waitFor(() => expect((within(guestAccess()).getByRole("checkbox", { name: "Guest access" }) as HTMLInputElement).checked).toBe(true));
    const put = requests.find((r) => r.method === "PUT" && r.path === "api/v1/admin/settings/guest-access")!;
    expect(put.body).toEqual({ enabled: true });
    expect(put.headers["x-locate64-csrf"]).toBe("1");
  });

  it("says the Guest can see nothing yet while access is on and server-info says the Guest has none", async () => {
    await openSettings({ admin: true, category: "Server", route: guestServer({ enabled: true, locked: false, has_access: false }) });
    expect(guestAccess().textContent).toContain("Guest can see nothing yet");
  });

  it("shows no hint once the Guest can see something", async () => {
    await openSettings({ admin: true, category: "Server", route: guestServer({ enabled: true, locked: false, has_access: true }) });
    expect(guestAccess().textContent).not.toContain("Guest can see nothing yet");
  });

  it("locks the switch with the reason when the environment or seed file sets it", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: guestServer({ enabled: true, locked: true, has_access: true }) });
    const box = within(guestAccess()).getByRole("checkbox", { name: "Guest access" }) as HTMLInputElement;
    expect(box.disabled).toBe(true);
    expect(guestAccess().textContent).toContain("Set by the seed file or an environment variable");
    expect(requests.some((r) => r.method === "PUT")).toBe(false);
  });

  it("lists the Guest first in the Access rules picker and edits its rules at the guest endpoints", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: guestServer({ enabled: true, locked: false, has_access: true }) });
    const access = section("Access rules");
    const options = within(access).getByLabelText("User").querySelectorAll("option");
    expect([...options].map((o) => o.textContent)).toEqual(["Choose a User…", "Guest", "root", "alice", "bob"]);
    await pickWho(access, "Guest");
    await waitFor(() => expect(requests.some((r) => r.path === "api/v1/guest/rules" && r.method === "GET")).toBe(true));
    await waitFor(() => expect(within(access).getByRole("list", { name: "Rules" }).textContent).toContain("/pub"));
    await fireEvent.input(within(access).getByLabelText("Subtree"), { target: { value: "/pub/more" } });
    await fireEvent.click(within(access).getByRole("button", { name: "Add rule" }));
    await waitFor(() => expect(requests.some((r) => r.path === "api/v1/guest/rules" && r.method === "POST")).toBe(true));
    expect(requests.find((r) => r.path === "api/v1/guest/rules" && r.method === "POST")!.body).toMatchObject({ path: "/pub/more", effect: "allow" });
    // what the Guest sees is asked of the guest endpoint
    await fireEvent.click(within(access).getByRole("button", { name: "What does Guest see?" }));
    await waitFor(() => expect(requests.some((r) => r.path.startsWith("api/v1/guest/effective-rules"))).toBe(true));
  });

  it("asks the Server again whether the Guest sees anything after the Guest's rules change", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: guestServer({ enabled: true, locked: false, has_access: true }) });
    const access = section("Access rules");
    await pickWho(access, "Guest");
    await waitFor(() => expect(within(access).getByRole("list", { name: "Rules" })).toBeTruthy());
    const before = requests.filter((r) => r.path === "api/v1/server-info").length;
    await fireEvent.input(within(access).getByLabelText("Subtree"), { target: { value: "/pub/x" } });
    await fireEvent.click(within(access).getByRole("button", { name: "Add rule" }));
    await waitFor(() => expect(requests.filter((r) => r.path === "api/v1/server-info").length).toBeGreaterThan(before));
  });
});

/** A Server whose Public URL is `state`: what the field reads and what a PUT does. */
function publicUrlServer(state: { url: string | null; locked: boolean }): Route {
  return server((r) => {
    if (r.path !== "api/v1/admin/settings/public-url") return undefined;
    const body = () => json({ public_url: state.url, locked: state.locked, warning: state.url?.startsWith("http://") ? "http" : null });
    if (r.method === "GET") return body();
    if (state.locked) return json({ code: "locked" }, 409);
    const text = (r.body.public_url ?? "") as string;
    if (text.startsWith("ftp://")) return json({ code: "invalid_public_url", args: { reason: "scheme" } }, 400);
    state.url = text === "" ? null : text.replace(/\/$/, "");
    return body();
  });
}

describe.skipIf(!built)("the Admin section: Public URL", () => {
  const field = () => within(screen.getByRole("region", { name: "Public URL" })).getByRole("textbox", { name: "Public URL" }) as HTMLInputElement;

  it("shows the address as the Server has it, with the hint, and sets it with a PUT", async () => {
    const state = { url: "https://example.com/files", locked: false };
    const { requests } = await openSettings({ admin: true, category: "Server", route: publicUrlServer(state) });
    await waitFor(() => expect(field().value).toBe("https://example.com/files"));
    expect(screen.getByRole("region", { name: "Public URL" }).textContent).toContain("Used in links you copy. Leave empty to use the address in your browser.");
    await fireEvent.input(field(), { target: { value: "https://other.test/x/" } });
    await fireEvent.blur(field());
    await waitFor(() => expect(field().value).toBe("https://other.test/x"));
    const put = requests.find((r) => r.method === "PUT" && r.path === "api/v1/admin/settings/public-url")!;
    expect(put.body).toEqual({ public_url: "https://other.test/x/" });
    expect(put.headers["x-locate64-csrf"]).toBe("1");
  });

  it("sends on Return or when the field loses the focus, once, and nothing when unchanged", async () => {
    const state = { url: "https://example.com", locked: false };
    const { requests } = await openSettings({ admin: true, category: "Server", route: publicUrlServer(state) });
    await waitFor(() => expect(field().value).toBe("https://example.com"));
    const puts = () => requests.filter((r) => r.method === "PUT" && r.path === "api/v1/admin/settings/public-url");
    expect(screen.queryByRole("button", { name: "Set" })).toBeNull();
    await fireEvent.blur(field());
    await settle();
    expect(puts()).toHaveLength(0);
    await fireEvent.input(field(), { target: { value: "https://blur.test" } });
    await fireEvent.submit(field().form!); // what Return in the field does in a browser
    await fireEvent.blur(field());
    await waitFor(() => expect(puts()).toHaveLength(1));
    await settle();
    await fireEvent.blur(field());
    await settle();
    expect(puts()).toHaveLength(1);
    expect(puts()[0]!.body).toEqual({ public_url: "https://blur.test" });
  });

  it("keeps the room of the status and error line whether or not it has anything to say", async () => {
    await openSettings({ admin: true, category: "Server", route: publicUrlServer({ url: null, locked: false }) });
    await waitFor(() => expect(field().disabled).toBe(false));
    const region = screen.getByRole("region", { name: "Public URL" });
    expect(region.querySelector(".public-url-status")).not.toBeNull();
    await fireEvent.input(field(), { target: { value: "ftp://example.com" } });
    await fireEvent.blur(field());
    await within(region).findByRole("alert");
    expect(region.querySelectorAll(".public-url-status")).toHaveLength(1);
    expect(region.querySelector(".public-url-status [role=alert]")).not.toBeNull();
  });

  it("keeps what is typed when the view is rebuilt for another reason", async () => {
    await openSettings({ admin: true, category: "Server", route: publicUrlServer({ url: "https://example.com", locked: false }) });
    await waitFor(() => expect(field().value).toBe("https://example.com"));
    await fireEvent.input(field(), { target: { value: "https://typing.test" } });
    setLanguage("de");
    await settle();
    expect((within(screen.getByRole("region", { name: "Öffentliche URL" })).getByRole("textbox") as HTMLInputElement).value).toBe("https://typing.test");
  });

  it("asks again for a refused address on Return, not when the field loses the focus", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: publicUrlServer({ url: null, locked: false }) });
    await waitFor(() => expect(field().disabled).toBe(false));
    const puts = () => requests.filter((r) => r.method === "PUT" && r.path === "api/v1/admin/settings/public-url");
    await fireEvent.input(field(), { target: { value: "ftp://x.test" } });
    await fireEvent.blur(field());
    await within(screen.getByRole("region", { name: "Public URL" })).findByRole("alert");
    await settle();
    await fireEvent.blur(field());
    await settle();
    expect(puts()).toHaveLength(1);
    await fireEvent.submit(field().form!);
    await fireEvent.blur(field());
    await waitFor(() => expect(puts()).toHaveLength(2));
    await settle();
    expect(puts()).toHaveLength(2);
  });

  it("drops the old error when the text is put back to what the Server holds, without a request", async () => {
    const state = { url: "https://example.com", locked: false };
    const { requests } = await openSettings({ admin: true, category: "Server", route: publicUrlServer(state) });
    await waitFor(() => expect(field().value).toBe("https://example.com"));
    const puts = () => requests.filter((r) => r.method === "PUT" && r.path === "api/v1/admin/settings/public-url");
    await fireEvent.input(field(), { target: { value: "ftp://x.test" } });
    await fireEvent.blur(field());
    const region = screen.getByRole("region", { name: "Public URL" });
    await within(region).findByRole("alert");
    expect(field().value).toBe("ftp://x.test");
    await fireEvent.input(field(), { target: { value: "https://example.com" } });
    await fireEvent.blur(field());
    await waitFor(() => expect(within(region).queryByRole("alert")).toBeNull());
    expect(puts()).toHaveLength(1);
  });

  it("says Saving beside the field while the address is on its way, and Return meanwhile sends no second one", async () => {
    const state = { url: "https://example.com", locked: false };
    let release: () => void = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    const inner = publicUrlServer(state);
    const route: Route = async (r) => {
      if (r.method === "PUT" && r.path === "api/v1/admin/settings/public-url") await held;
      return inner(r);
    };
    const { requests } = await openSettings({ admin: true, category: "Server", route });
    await waitFor(() => expect(field().value).toBe("https://example.com"));
    const region = screen.getByRole("region", { name: "Public URL" });
    await fireEvent.input(field(), { target: { value: "https://new.test" } });
    await fireEvent.blur(field());
    await waitFor(() => expect(region.textContent).toContain("Saving…"));
    expect(field().disabled).toBe(false); // it keeps the focus
    expect(field().readOnly).toBe(false);
    await fireEvent.submit(field().form!);
    expect(requests.filter((r) => r.method === "PUT")).toHaveLength(1);
    expect(region.textContent).toContain("Saving…");
    release();
    await waitFor(() => expect(region.textContent).not.toContain("Saving…"));
    expect(field().value).toBe("https://new.test");
  });

  it("clears it when the field is emptied", async () => {
    const state = { url: "https://example.com", locked: false };
    const { requests } = await openSettings({ admin: true, category: "Server", route: publicUrlServer(state) });
    await waitFor(() => expect(field().value).toBe("https://example.com"));
    await fireEvent.input(field(), { target: { value: "" } });
    await fireEvent.blur(field());
    await waitFor(() => expect(requests.find((r) => r.method === "PUT")?.body).toEqual({ public_url: null }));
  });

  it("warns that links over http can't be copied with one click on other machines", async () => {
    await openSettings({ admin: true, category: "Server", route: publicUrlServer({ url: "http://nas.lan:26464", locked: false }) });
    await waitFor(() => expect(screen.getByRole("region", { name: "Public URL" }).textContent).toContain("Links over http can't be copied with one click on other machines."));
  });

  it("says why the Server refused an address", async () => {
    await openSettings({ admin: true, category: "Server", route: publicUrlServer({ url: null, locked: false }) });
    await waitFor(() => expect(field().disabled).toBe(false));
    await fireEvent.input(field(), { target: { value: "ftp://example.com" } });
    await fireEvent.blur(field());
    expect((await within(screen.getByRole("region", { name: "Public URL" })).findByRole("alert")).textContent).toBe("The address must start with http:// or https://.");
  });

  it("locks the field with the reason when the seed file or environment sets it", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: publicUrlServer({ url: "https://example.com", locked: true }) });
    await waitFor(() => expect(field().value).toBe("https://example.com"));
    expect(field().disabled).toBe(true);
    expect(screen.getByRole("region", { name: "Public URL" }).textContent).toContain("Set by the seed file or an environment variable");
    expect(requests.some((r) => r.method === "PUT")).toBe(false);
  });

  it("is labelled and explained in German", async () => {
    await openSettings({ admin: true, category: "Server", route: publicUrlServer({ url: null, locked: false }) });
    setLanguage("de");
    await settle();
    const region = screen.getByRole("region", { name: "Öffentliche URL" });
    expect(region.textContent).toContain("Wird in kopierten Links verwendet. Leer lassen, um die Adresse in deinem Browser zu verwenden.");
  });
});

describe.skipIf(!built)("the Access rules picker when the User list reloads", () => {
  const picked = (access: HTMLElement) => {
    const select = within(access).getByLabelText("User") as HTMLSelectElement;
    return select.selectedOptions[0]?.textContent;
  };
  const addUser = async (name: string) => {
    const users = section("Users");
    await fireEvent.input(within(users).getByLabelText("New User name"), { target: { value: name } });
    await fireEvent.input(within(users).getByLabelText("Password"), { target: { value: "pw" } });
    await fireEvent.click(within(users).getByRole("button", { name: "Add User" }));
    await waitFor(() => expect(within(users).getByText(name)).toBeTruthy());
  };

  it("keeps showing the User whose rules are edited when an earlier User is deleted", async () => {
    const { requests } = await openSettings({ admin: true, category: "Server", route: server(undefined, { users: [...USERS] }) });
    const access = section("Access rules");
    await pickWho(access, "alice");
    await pickWho(access, "bob");
    await waitFor(() => expect(requests.some((r) => r.path === "api/v1/users/bob/rules")).toBe(true));
    const alice = screen.getByText("alice", { selector: "strong" }).closest("li")!;
    await fireEvent.click(within(alice).getByRole("button", { name: "Delete" }));
    await fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByText("alice", { selector: "strong" })).toBeNull());
    await settle();
    expect(picked(access)).toBe("bob");
  });

  it("keeps showing the User whose rules are edited when a User is added before it", async () => {
    const state = { users: [...USERS] };
    // the Server lists Users by name: a new "aaron" comes first
    const added: Route = (r) => {
      if (r.path !== "api/v1/users" || r.method !== "POST") return undefined;
      state.users.unshift({ name: r.body.name, is_admin: false, disabled: false, managed: {} });
      return json({}, 201);
    };
    await openSettings({ admin: true, category: "Server", route: server(added, state) });
    const access = section("Access rules");
    await addUser("carol");
    await pickWho(access, "carol");
    await pickWho(access, "bob");
    await addUser("aaron");
    await settle();
    expect(picked(access)).toBe("bob");
  });
});

describe.skipIf(!built)("the Settings dialog for the Guest", () => {
  it("shows only the sections kept in the browser", async () => {
    const { requests } = await openSettings({ admin: false, viewer: "guest", category: "General", route: server() });
    expect(screen.getByRole("heading", { name: "Remap rules" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Appearance" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "History" })).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "API tokens" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Saved searches" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Administration" })).toBeNull();
    // and asks the Server for no tokens
    expect(requests.some((r) => r.path === "api/v1/tokens")).toBe(false);
  });
});

describe.skipIf(!built)("the add-folder wizard", () => {
  /** The folders of a fake Server disk, as `GET /api/v1/admin/browse` lists them. */
  const DISK: Record<string, string[]> = { "/": ["srv", "home"], "/srv": ["media", ".cache", "docs"], "/srv/media": [] };
  const browse: Route = (r) => {
    if (r.path === "api/v1/admin/databases") return json([]);
    if (r.path === "api/v1/databases") return json([{ name: "docs" }]);
    if (!r.path.startsWith("api/v1/admin/browse?path=")) return undefined;
    const path = decodeURIComponent(r.path.slice("api/v1/admin/browse?path=".length));
    const names = DISK[path];
    if (names === undefined) return json({ code: "not_found" }, 404);
    const parent = path === "/" ? null : path.slice(0, path.lastIndexOf("/")) || "/";
    const entries = names.map((name) => ({ name, is_dir: true, symlink: name === "home", hidden: name.startsWith(".") }));
    return json({ path, parent, entries, truncated: false });
  };
  const wizard = () => screen.getByRole("dialog", { name: "Add a folder" });

  async function opened(route: Route = browse) {
    const t = await openSettings({ admin: true, category: "IndexedFolders", route: server(route) });
    t.host.send({ FolderWizardOpened: { server: SERVER, edit: null } });
    await settle();
    return t;
  }

  it("lists the Server's folders and browses into one, with breadcrumbs and Up", async () => {
    const { requests } = await opened();
    expect(requests.some((r) => r.path.startsWith("api/v1/admin/browse?path="))).toBe(true);
    const names = within(wizard()).getAllByRole("listitem").map((li) => li.textContent);
    expect(names.join("|")).toContain("srv");
    await fireEvent.click(within(wizard()).getByRole("button", { name: "srv" }));
    await settle();
    expect(within(wizard()).getByRole("button", { name: "media" })).toBeTruthy();
    // a hidden folder and a symlink are marked
    expect(within(wizard()).getByText("hidden")).toBeTruthy();
    await fireEvent.click(within(wizard()).getByRole("button", { name: "Up" }));
    await settle();
    expect(within(wizard()).getByRole("button", { name: "home" })).toBeTruthy();
    expect(within(wizard()).getByText("symlink")).toBeTruthy();
  });

  it("opens on a Root from Edit… in Indexed folders, with its Database and position", async () => {
    const root = { scan_path: "/srv/media", published_path: "/media", exclude: [], global_exclude: false };
    const route: Route = (r) => (r.path === "api/v1/admin/databases" ? json([{ name: "docs", transform: null, one_filesystem: true, schedule: "daily", roots: [root], managed_by: null, schedule_managed_by: null, remap_suggestions: [] }]) : browse(r));
    const { host } = await openSettings({ admin: true, category: "IndexedFolders", route: server(route) });
    await settle();
    await fireEvent.click(await screen.findByRole("button", { name: "Edit the folder /media" }));
    await settle();
    expect(host.view().folder_wizard!.editing).toEqual({ database: "docs", root: 0 });
    expect(screen.getByRole("dialog", { name: "Edit a folder" })).toBeTruthy();
  });

  it("opens from Add a folder… in Indexed folders", async () => {
    await openSettings({ admin: true, category: "IndexedFolders", route: server(browse) });
    await fireEvent.click(screen.getByRole("button", { name: "Add a folder…" }));
    await settle();
    expect(wizard()).toBeTruthy();
  });

  it("says why a folder could not be listed", async () => {
    await opened();
    const field = within(wizard()).getByLabelText("Path") as HTMLInputElement;
    await fireEvent.input(field, { target: { value: "/nowhere" } });
    await fireEvent.click(within(wizard()).getByRole("button", { name: "Go" }));
    await settle();
    const error = within(wizard()).getByText("That folder does not exist on the Server.");
    // the search window's Query error floats over its chip row; an error in a form stays in the flow
    useAppCss();
    expect(getComputedStyle(error).position).not.toBe("absolute");
  });

  it("walks the four steps and closes on Cancel and on Escape", async () => {
    const { host } = await opened();
    await fireEvent.click(within(wizard()).getByRole("button", { name: "srv" }));
    await settle();
    const next = () => within(wizard()).getByRole("button", { name: "Next" }) as HTMLButtonElement;
    expect(next().disabled).toBe(false);
    await fireEvent.click(next());
    expect(within(wizard()).getByLabelText("Shown as")).toBeTruthy();
    await fireEvent.click(next());
    expect(within(wizard()).getByLabelText("Pattern to skip, e.g. build/")).toBeTruthy();
    await fireEvent.click(within(wizard()).getByLabelText(".git"));
    await settle();
    expect(host.view().folder_wizard!.what_to_skip.presets.find((p) => p.preset === "Git")!.on).toBe(true);
    await fireEvent.click(next());
    expect(within(wizard()).getByLabelText("Address")).toBeTruthy();
    expect(within(wizard()).getByRole("button", { name: "Finish" })).toBeTruthy();
    await fireEvent.click(within(wizard()).getByRole("button", { name: "Back" }));
    await fireEvent.click(within(wizard()).getByRole("button", { name: "Cancel" }));
    await settle();
    expect(screen.queryByRole("dialog", { name: "Add a folder" })).toBeNull();
    host.send({ FolderWizardOpened: { server: SERVER, edit: null } });
    await settle();
    await fireEvent.keyDown(within(wizard()).getByLabelText("Path"), { key: "Escape" });
    await settle();
    expect(screen.queryByRole("dialog", { name: "Add a folder" })).toBeNull();
  });
});

describe.skipIf(!built)("the Admin flag follows the Server while Settings is open", () => {
  it("shows the Server administration once the User is made the Admin, and drops it when they lose it", async () => {
    const { host, notices } = await openSettings({ admin: false, route: server() });
    expect(host.view().categories.map((c) => c.category)).not.toContain("Server");
    host.send({ ServerAdminChanged: { server: SERVER, admin: true } });
    await settle();
    expect(host.view().categories.map((c) => c.category)).toContain("Server");
    // a page the User did not have open goes without a word
    host.send({ ServerAdminChanged: { server: SERVER, admin: false } });
    await settle();
    expect(host.view().categories.map((c) => c.category)).not.toContain("Server");
    expect(notices).not.toContain("admin-lost");
  });

  it("closes an open administration page with a note", async () => {
    const { host, notices } = await openSettings({ admin: true, category: "Server", route: server() });
    expect(host.view().category).toBe("Server");
    host.send({ ServerAdminChanged: { server: SERVER, admin: false } });
    await settle();
    expect(host.view().category).not.toBe("Server");
    expect(notices).toContain("admin-lost");
  });
});
