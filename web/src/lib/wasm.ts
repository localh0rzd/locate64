import init, { SearchWindowModel, SettingsWindowModel, hitLinkRoute as routeOfHitLink, transformPresets } from "./wasm/locate64_wasm.js";
import type { FollowedHitLink, Model, SettingsModel, TransformPresetChoice } from "./types";

/** Loads the model's module (the .wasm is fetched next to it, hashed by the build) and builds the model. */
export async function createModel(sources: unknown, platform: unknown): Promise<Model> {
  await init();
  return new SearchWindowModel(JSON.stringify(sources), JSON.stringify(platform));
}

/** The Transforms a Database can have, as the model offers them (after the module is loaded). */
export async function loadTransformPresets(): Promise<TransformPresetChoice[]> {
  await init();
  return JSON.parse(transformPresets()) as TransformPresetChoice[];
}

/** The settings model, over the same module. */
export async function createSettingsModel(platform: unknown): Promise<SettingsModel> {
  await init();
  return new SettingsWindowModel(JSON.stringify(platform));
}

/** Where following a Hit link leads (decided by the model): `query` is the address's `location.search`. */
export async function hitLinkRoute(query: string, access: "signed_out" | "guest" | "user", databases: string[]): Promise<FollowedHitLink> {
  await init();
  return JSON.parse(routeOfHitLink(query, access, JSON.stringify(databases))) as FollowedHitLink;
}
