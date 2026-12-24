import { apiUrl } from "./base";
import { reportFrom } from "./server-events";
import { JSON_WRITE_HEADERS, WRITE_HEADERS, errorCode, fetchServerInfo } from "./http";
import type {
  AccessAction,
  AccessPrincipal,
  AdminCall,
  AccessPermission,
  AdminAction,
  AdminFailure,
  AdminOutcome,
  BrowseFailure,
  CredentialAction,
  FolderListing,
  ManagedBy,
  ServerDatabaseAction,
  ServerDatabaseSpec,
  ServerFieldProblem,
  ServerRemapSuggestion,
  ServerUpdateState,
} from "./types";

/** The model's `Result<AdminOutcome, AdminFailure>` as JSON. */
export type AdminResult = { Ok: AdminOutcome } | { Err: AdminFailure };

/** Pages of a picker search that are read at most (as the desktop host does). */
const BROWSE_PAGES = 10;

interface Call {
  method: "GET" | "POST" | "PUT" | "PATCH" | "DELETE";
  path: string;
  body?: unknown;
}

const enc = encodeURIComponent;

/** The `call` the model's answer names: the action without its passwords. */
export function callOf(action: AdminAction): AdminCall {
  if (typeof action === "object" && "CreateUser" in action) return { CreateUser: { name: action.CreateUser.name } };
  if (typeof action === "object" && "ResetPassword" in action) return { ResetPassword: { name: action.ResetPassword.name } };
  return action;
}

function ruleBody(rule: { database: string; path: string | null; effect: string; permission: AccessPermission }) {
  return { database: rule.database, path: rule.path, effect: rule.effect.toLowerCase(), permission: rule.permission.toLowerCase() };
}

function specBody(spec: ServerDatabaseSpec) {
  return {
    name: spec.name,
    transform: spec.transform,
    one_filesystem: spec.one_filesystem,
    schedule: spec.schedule,
    roots: spec.roots.map((r) => ({
      scan_path: r.scan_path,
      published_path: r.published_path,
      exclude: r.exclude,
      global_exclude: r.global_exclude,
    })),
  };
}

function accessCall(a: AccessAction): Call {
  if (a === "ListDatabases") return { method: "GET", path: "api/v1/databases" };
  const base = (who: AccessPrincipal) => (who === "Guest" ? "api/v1/guest" : `api/v1/users/${enc(who.User)}`);
  const rules = (who: AccessPrincipal) => `${base(who)}/rules`;
  if ("ListRules" in a) return { method: "GET", path: rules(a.ListRules.who) };
  if ("AddRule" in a) return { method: "POST", path: rules(a.AddRule.who), body: ruleBody(a.AddRule.rule) };
  if ("ReplaceRule" in a) {
    const r = a.ReplaceRule;
    return { method: "PUT", path: `${rules(r.who)}/${r.id}`, body: ruleBody(r.rule) };
  }
  if ("DeleteRule" in a) return { method: "DELETE", path: `${rules(a.DeleteRule.who)}/${a.DeleteRule.id}` };
  if ("Preview" in a) {
    const { who, database } = a.Preview;
    const query = database === null ? "" : `?database=${enc(database)}`;
    return { method: "GET", path: `${base(who)}/effective-rules${query}` };
  }
  return {
    method: "POST",
    path: "api/v1/search",
    body: { query: a.BrowseDirectories.query, databases: [a.BrowseDirectories.database], sort: "path", stream: false },
  };
}

function databaseCall(a: ServerDatabaseAction): Call {
  const database = (name: string) => `api/v1/admin/databases/${enc(name)}`;
  if (a === "List") return { method: "GET", path: "api/v1/admin/databases" };
  if (a === "Status") return { method: "GET", path: "api/v1/databases" };
  if (a === "GetExclude") return { method: "GET", path: "api/v1/admin/exclude" };
  if ("SetExclude" in a) return { method: "PUT", path: "api/v1/admin/exclude", body: { patterns: a.SetExclude } };
  if ("Create" in a) return { method: "POST", path: "api/v1/admin/databases", body: specBody(a.Create) };
  if ("Replace" in a) return { method: "PUT", path: database(a.Replace.name), body: specBody(a.Replace) };
  if ("Delete" in a) return { method: "DELETE", path: database(a.Delete.name) };
  if ("TriggerUpdate" in a) return { method: "POST", path: `${database(a.TriggerUpdate.name)}/update` };
  if ("StopUpdate" in a) return { method: "DELETE", path: `${database(a.StopUpdate.name)}/update` };
  if ("History" in a) return { method: "GET", path: `${database(a.History.name)}/updates` };
  return {
    method: "PUT",
    path: `${database(a.SetRemapSuggestions.name)}/remap-suggestions`,
    body: { rules: a.SetRemapSuggestions.rules.map((r) => ({ from: r.from, to: r.to })) },
  };
}

function credentialCall(a: CredentialAction): Call {
  const base = (user: string, what: string) => `api/v1/users/${enc(user)}/${what}`;
  if ("ListTokens" in a) return { method: "GET", path: base(a.ListTokens.user, "tokens") };
  if ("RevokeToken" in a) return { method: "DELETE", path: `${base(a.RevokeToken.user, "tokens")}/${a.RevokeToken.id}` };
  if ("ListSessions" in a) return { method: "GET", path: base(a.ListSessions.user, "sessions") };
  if ("EndSession" in a) return { method: "DELETE", path: `${base(a.EndSession.user, "sessions")}/${a.EndSession.id}` };
  return { method: "POST", path: base(a.CreateSignInLink.user, "sign-in-link") };
}

/** The HTTP call an Admin action stands for. */
export function callFor(action: AdminAction): Call {
  if (action === "ListUsers") return { method: "GET", path: "api/v1/users" };
  const user = (name: string) => `api/v1/users/${enc(name)}`;
  if ("CreateUser" in action) return { method: "POST", path: "api/v1/users", body: { name: action.CreateUser.name, password: action.CreateUser.password } };
  if ("SetDisabled" in action) return { method: "PATCH", path: user(action.SetDisabled.name), body: { disabled: action.SetDisabled.disabled } };
  if ("ResetPassword" in action) return { method: "PATCH", path: user(action.ResetPassword.name), body: { password: action.ResetPassword.password } };
  if ("DeleteUser" in action) return { method: "DELETE", path: user(action.DeleteUser.name) };
  if ("Access" in action) return accessCall(action.Access);
  if ("Databases" in action) return databaseCall(action.Databases);
  if ("GuestAccess" in action) {
    const a = action.GuestAccess;
    const path = "api/v1/admin/settings/guest-access";
    return a === "Get" ? { method: "GET", path } : { method: "PUT", path, body: { enabled: a.Set.enabled } };
  }
  if ("PublicUrl" in action) {
    const a = action.PublicUrl;
    const path = "api/v1/admin/settings/public-url";
    return a === "Get" ? { method: "GET", path } : { method: "PUT", path, body: { public_url: a.Set.url === "" ? null : a.Set.url } };
  }
  return credentialCall(action.Credentials);
}

// ---- reading the Server's answers ----

type Json = unknown;
/** A JSON object whose members are read with the guards below. */
type Obj = { [key: string]: unknown };
const obj = (v: Json): Obj => (typeof v === "object" && v !== null ? (v as Obj) : {});

const managed = (v: Json): ManagedBy | null => (v === "seed" ? "Seed" : v === "env" ? "Env" : null);
const permission = (v: Json): AccessPermission | null => (v === "content" ? "Content" : v === "metadata" ? "Metadata" : null);
const strings = (v: Json): string[] => (Array.isArray(v) ? v.filter((s) => typeof s === "string") : []);
const list = (v: Json): Obj[] => (Array.isArray(v) ? v.map(obj) : []);
const isStr = (v: Json): v is string => typeof v === "string";
const isNum = (v: Json): v is number => typeof v === "number";

const UPDATE_STATES: Record<string, ServerUpdateState> = {
  idle: "Idle",
  queued: "Queued",
  running: "Running",
  failed: "Failed",
  never_updated: "NeverUpdated",
  unreadable: "Unreadable",
};

function remapRules(v: Json): ServerRemapSuggestion[] {
  return list(v).flatMap((r) => (isStr(r.from) && isStr(r.to) ? [{ from: r.from, to: r.to }] : []));
}

function fieldProblems(body: Json): ServerFieldProblem[] {
  return list(obj(obj(body).args).errors).flatMap((e) => (isStr(e.field) && isStr(e.problem) ? [{ field: e.field, problem: e.problem }] : []));
}

const serverError = (): never => {
  throw "ServerError" satisfies AdminFailure;
};

function items(body: Json): Obj[] {
  if (!Array.isArray(body)) return serverError();
  return body.map(obj);
}

function credentialOutcome(a: CredentialAction, json: Json): AdminOutcome {
  const body = obj(json);
  if ("ListTokens" in a) {
    return { Tokens: items(body).flatMap((t) => (isNum(t.id) && isStr(t.name) && isNum(t.created) ? [{ id: t.id, name: t.name, created: t.created }] : [])) };
  }
  if ("ListSessions" in a) {
    return { Sessions: items(body).flatMap((s) => (isNum(s.id) && isNum(s.expires) ? [{ id: s.id, expires: s.expires }] : [])) };
  }
  if ("CreateSignInLink" in a) {
    if (!isStr(body.path) || !isNum(body.expires)) return serverError();
    // with a Public URL the Server also returns the complete link, which the model shows as it is
    return { SignInLink: { path: body.path, url: isStr(body.url) ? body.url : null, expires: body.expires } };
  }
  return "Done";
}

function accessOutcome(a: AccessAction, body: Json): AdminOutcome {
  if (a === "ListDatabases") return { Databases: items(body).flatMap((d) => (isStr(d.name) ? [d.name] : [])) };
  if ("ListRules" in a) {
    return {
      Rules: items(body).flatMap((r) => {
        const p = permission(r.permission);
        const effect = r.effect === "allow" ? "Allow" : r.effect === "deny" ? "Deny" : null;
        if (!isNum(r.id) || !isStr(r.database) || p === null || effect === null) return [];
        return [{ id: r.id, rule: { database: r.database, path: isStr(r.path) ? r.path : null, effect, permission: p } }];
      }),
    };
  }
  if ("Preview" in a) return { Preview: previewsOf(body) };
  return "Done";
}

/** The effective Rule sets of an `effective-rules` answer (the Admin's per-User and the viewer's own). */
export function previewsOf(json: Json) {
  const access: Record<string, "None" | "Full" | "Restricted"> = { none: "None", full: "Full", restricted: "Restricted" };
  return items(json).flatMap((d) => {
    if (!isStr(d.database) || !isStr(d.access) || !(d.access in access)) return [];
    return [
      {
        database: d.database,
        access: access[d.access],
        allow: list(d.allow).flatMap((x) => {
          const p = permission(x.permission);
          return isStr(x.path) && p !== null ? [{ path: x.path, permission: p }] : [];
        }),
        deny: strings(d.deny),
        entries: isNum(d.entries) ? d.entries : null,
      },
    ];
  });
}

function databaseOutcome(a: ServerDatabaseAction, json: Json): AdminOutcome {
  const body = obj(json);
  if (a === "List") {
    return {
      ServerDatabases: items(body).flatMap((d) => {
        if (!isStr(d.name)) return [];
        return [
          {
            spec: {
              name: d.name,
              transform: isStr(d.transform) ? d.transform : null,
              one_filesystem: typeof d.one_filesystem === "boolean" ? d.one_filesystem : true,
              schedule: isStr(d.schedule) ? d.schedule : null,
              roots: list(d.roots).flatMap((r) =>
                isStr(r.scan_path) && isStr(r.published_path)
                  ? [{ scan_path: r.scan_path, published_path: r.published_path, exclude: strings(r.exclude), global_exclude: typeof r.global_exclude === "boolean" ? r.global_exclude : true }]
                  : [],
              ),
            },
            managed_by: managed(d.managed_by),
            schedule_managed_by: managed(d.schedule_managed_by),
            remap_suggestions: remapRules(d.remap_suggestions),
          },
        ];
      }),
    };
  }
  if (a === "GetExclude" || (typeof a === "object" && "SetExclude" in a)) {
    return { ServerExclusions: { patterns: strings(body.patterns), managed_by: managed(body.managed_by) } };
  }
  if (a === "Status") {
    return {
      ServerDatabaseStatuses: items(body).flatMap((d) => {
        const state = isStr(d.update_state) ? UPDATE_STATES[d.update_state] : undefined;
        if (!isStr(d.name) || state === undefined) return [];
        // the running Update's newest snapshot, read by the clock of the answer
        const progress = d.update_progress && typeof d.update_progress === "object" ? reportFrom(d.update_progress, Math.floor(Date.now() / 1000)) : null;
        return [{ name: d.name, state, last_updated: isNum(d.last_updated) ? d.last_updated : null, entries: isNum(d.entries) ? d.entries : 0, progress }];
      }),
    };
  }
  if (typeof a === "object" && "TriggerUpdate" in a) {
    const state = isStr(body.state) ? UPDATE_STATES[body.state] : undefined;
    return state === undefined ? serverError() : { UpdateStarted: state };
  }
  if (typeof a === "object" && "History" in a) {
    return {
      ServerUpdateHistory: {
        name: a.History.name,
        records: items(body).flatMap((u) => {
          if (!isNum(u.started) || !isNum(u.finished)) return [];
          let outcome;
          if (u.state === "succeeded") {
            outcome = {
              Succeeded: {
                entries: isNum(u.entries) ? u.entries : 0,
                error_count: isNum(u.error_count) ? u.error_count : 0,
                excluded_dirs: isNum(u.excluded_dirs) ? u.excluded_dirs : 0,
                errors: list(u.errors).flatMap((e) => (isStr(e.path) && isStr(e.message) ? [{ path: e.path, message: e.message }] : [])),
              },
            };
          } else if (u.state === "failed") {
            outcome = { Failed: { why: isStr(u.failure) ? u.failure : "" } };
          } else {
            return [];
          }
          return [{ started: u.started, finished: u.finished, duration_ms: isNum(u.duration_ms) ? u.duration_ms : 0, trigger: u.trigger === "schedule" ? ("Schedule" as const) : ("Manual" as const), outcome, error_list: u.error_list === true }];
        }),
      },
    };
  }
  return "Done";
}

export interface AdminApi {
  fetch: typeof fetch;
  base: string;
}

async function send(api: AdminApi, call: Call): Promise<Response> {
  const write = call.method !== "GET";
  return api.fetch(apiUrl(api.base, call.path), {
    method: call.method,
    credentials: "same-origin",
    ...(write ? { headers: call.body === undefined ? WRITE_HEADERS : JSON_WRITE_HEADERS } : {}),
    ...(call.body === undefined ? {} : { body: JSON.stringify(call.body) }),
  });
}

async function json(response: Response): Promise<Json> {
  try {
    return await response.json();
  } catch {
    return null;
  }
}

/** The directories of a picker search: the first page, then later pages of the stored result, up to `BROWSE_PAGES`. */
async function browsePages(api: AdminApi, first: Json): Promise<AdminOutcome> {
  const paths: string[] = [];
  let page = obj(first);
  for (let n = 1; n <= BROWSE_PAGES; n++) {
    if (!Array.isArray(page.hits)) return serverError();
    const hits = page.hits.map(obj);
    for (const h of hits) if (h.type === "dir" && isStr(h.path)) paths.push(h.path);
    const offset = (isNum(page.offset) ? page.offset : 0) + hits.length;
    const more = hits.length > 0 && (isNum(page.total) ? page.total : 0) > offset;
    const capped = page.capped === true;
    const id = more && isStr(page.result_id) ? page.result_id : null;
    if (id === null) return { Directories: { paths, truncated: more || capped } };
    if (n === BROWSE_PAGES) break;
    const response = await send(api, { method: "GET", path: `api/v1/search/${enc(id)}?offset=${offset}` });
    if (response.status === 200) page = obj(await json(response));
    // the stored result went away: what was read will do
    else if (response.status === 410) break;
    else if (response.status === 401) throw "NotSignedIn" satisfies AdminFailure;
    else return serverError();
  }
  return { Directories: { paths, truncated: true } };
}

/** Whether the Guest can see any Database (`server-info`), or `null` when the Server does not say. */
async function guestHasAccess(api: AdminApi): Promise<boolean | null> {
  return (await fetchServerInfo(api.fetch, api.base))?.guestHasAccess ?? null;
}

/** Why the Server refused a Public URL (400 `invalid_public_url`, `args.reason`). */
const PUBLIC_URL_REASONS: Record<string, AdminFailure> = {
  not_a_url: "PublicUrlNotAUrl",
  scheme: "PublicUrlScheme",
  query_or_fragment: "PublicUrlQueryOrFragment",
};

const CONFLICTS: Record<string, AdminFailure> = {
  user_exists: "UserExists",
  admin_protected: "AdminProtected",
  database_exists: "DatabaseExists",
  update_already_running: "UpdateRunning",
  database_busy: "DatabaseBusy",
  exclude_managed: "ExcludeManaged",
  locked: "GuestAccessLocked",
};

/** Executes one Admin action against the Server this page is served by (cookie session, CSRF header on writes). */
export async function runAdminAction(api: AdminApi, action: AdminAction): Promise<AdminResult> {
  try {
    const call = callFor(action);
    const response = await send(api, call);
    switch (response.status) {
      case 200:
      case 201:
      case 202:
      case 204:
        break;
      case 400: {
        if (typeof action === "object" && "PublicUrl" in action) return { Err: PUBLIC_URL_REASONS[obj(obj(await json(response)).args).reason as string] ?? "Invalid" };
        const problems = fieldProblems(await json(response));
        if (typeof action === "object" && "Databases" in action && problems.length > 0) return { Ok: { Rejected: problems } };
        return { Err: "Invalid" };
      }
      case 401:
        return { Err: "NotSignedIn" };
      case 403:
        return { Err: "NotAllowed" };
      case 404:
        // listing a User that is not there makes no sense: the Server is odd
        return { Err: action === "ListUsers" ? "ServerError" : "NotFound" };
      case 409:
        if (typeof action === "object" && "PublicUrl" in action) return { Err: (await errorCode(response)) === "locked" ? "PublicUrlLocked" : "ServerError" };
        return { Err: CONFLICTS[(await errorCode(response)) ?? ""] ?? "ServerError" };
      default:
        return { Err: "ServerError" };
    }
    if (action === "ListUsers") {
      return {
        Ok: {
          Users: items(await json(response)).flatMap((u) =>
            isStr(u.name)
              ? [
                  {
                    name: u.name,
                    is_admin: u.is_admin === true,
                    disabled: u.disabled === true,
                    managed: { password: managed(obj(u.managed).password), disabled: managed(obj(u.managed).disabled), rules: managed(obj(u.managed).rules), exists: managed(obj(u.managed).exists) },
                  },
                ]
              : [],
          ),
        },
      };
    }
    if (typeof action === "object" && "Access" in action) {
      const a = action.Access;
      const body = await json(response);
      if (typeof a === "object" && "BrowseDirectories" in a) return { Ok: await browsePages(api, body) };
      return { Ok: accessOutcome(a, body) };
    }
    if (typeof action === "object" && "Databases" in action) return { Ok: databaseOutcome(action.Databases, await json(response)) };
    if (typeof action === "object" && "Credentials" in action) return { Ok: credentialOutcome(action.Credentials, await json(response)) };
    if (typeof action === "object" && "GuestAccess" in action) {
      const body = obj(await json(response));
      if (typeof body.enabled !== "boolean") return serverError();
      return { Ok: { GuestAccess: { enabled: body.enabled, locked: body.locked === true, has_access: await guestHasAccess(api) } } };
    }
    if (typeof action === "object" && "PublicUrl" in action) {
      const body = obj(await json(response));
      if (body.public_url !== null && !isStr(body.public_url)) return serverError();
      return { Ok: { PublicUrl: { url: body.public_url, locked: body.locked === true, warning_http: body.warning === "http" } } };
    }
    return { Ok: "Done" };
  } catch (e) {
    return { Err: typeof e === "string" && e in FAILURES ? (e as AdminFailure) : "Unreachable" };
  }
}

const FAILURES: Record<AdminFailure, true> = {
  Unreachable: true,
  NotSignedIn: true,
  NotAllowed: true,
  GuestAccessLocked: true,
  PublicUrlLocked: true,
  PublicUrlNotAUrl: true,
  PublicUrlScheme: true,
  PublicUrlQueryOrFragment: true,
  UserExists: true,
  DatabaseExists: true,
  UpdateRunning: true,
  ExcludeManaged: true,
  DatabaseBusy: true,
  AdminProtected: true,
  NotFound: true,
  Invalid: true,
  ServerError: true,
};

/** What `RemapSuggestionsReported` carries: the model's `Result<Vec<RemapRuleText>, RemapSuggestionsFailure>`. */
export type SuggestionsResult = { Ok: { from: string; to: string }[] } | { Err: "NotSignedIn" | "Unreachable" | { Status: number } };

/** The suggested Remap rules of every Database of the Server, in Database order (cookie session, same origin). */
export async function fetchRemapSuggestions(api: AdminApi): Promise<SuggestionsResult> {
  try {
    const get = async (path: string): Promise<{ Ok: Json } | { Err: "NotSignedIn" | { Status: number } }> => {
      const response = await api.fetch(apiUrl(api.base, path), { credentials: "same-origin" });
      if (response.status === 401) return { Err: "NotSignedIn" };
      if (response.status !== 200) return { Err: { Status: response.status } };
      return { Ok: await json(response) };
    };
    const databases = await get("api/v1/databases");
    if ("Err" in databases) return databases;
    const rules: { from: string; to: string }[] = [];
    for (const d of list(databases.Ok)) {
      if (!isStr(d.name)) continue;
      const body = await get(`api/v1/databases/${enc(d.name)}/remap-suggestions`);
      if ("Err" in body) return body;
      rules.push(...remapRules(obj(body.Ok).rules));
    }
    return { Ok: rules };
  } catch {
    return { Err: "Unreachable" };
  }
}

/** The model's `Result<FolderListing, BrowseFailure>` as JSON; a lost session is the host's to handle. */
export type BrowseResult = { Ok: FolderListing } | { Err: BrowseFailure | "NotSignedIn" };

const BROWSE_FAILURES: Record<string, BrowseFailure> = {
  not_found: "NotFound",
  not_a_directory: "NotADirectory",
  permission_denied: "PermissionDenied",
  invalid_request: "InvalidPath",
};

/** `GET /api/v1/admin/browse?path=`: the subfolders of a folder on the Server's disk, for the add-folder wizard. */
export async function browseFolder(api: AdminApi, path: string): Promise<BrowseResult> {
  try {
    const response = await api.fetch(apiUrl(api.base, `api/v1/admin/browse?path=${enc(path)}`), { credentials: "same-origin" });
    if (response.status === 401) return { Err: "NotSignedIn" };
    if (!response.ok) return { Err: BROWSE_FAILURES[(await errorCode(response)) ?? ""] ?? "Failed" };
    const body = obj(await json(response));
    if (!isStr(body.path)) return { Err: "Failed" };
    const entries = list(body.entries)
      .filter((e) => isStr(e.name) && e.is_dir !== false)
      .map((e) => ({ name: e.name as string, symlink: e.symlink === true, hidden: e.hidden === true }));
    return { Ok: { path: body.path, parent: isStr(body.parent) ? body.parent : null, entries, truncated: body.truncated === true } };
  } catch {
    return { Err: "Failed" };
  }
}
