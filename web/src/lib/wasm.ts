import init, { SearchWindowModel, SettingsWindowModel } from "./wasm/locate64_wasm.js";
import type { Model, SettingsModel } from "./types";

/** Loads the model's module (the .wasm is fetched next to it, hashed by the build) and builds the model. */
export async function createModel(sources: unknown, platform: unknown): Promise<Model> {
  await init();
  return new SearchWindowModel(JSON.stringify(sources), JSON.stringify(platform));
}

/** The settings model, over the same module. */
export async function createSettingsModel(platform: unknown): Promise<SettingsModel> {
  await init();
  return new SettingsWindowModel(JSON.stringify(platform));
}
