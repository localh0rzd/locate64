import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";

// The Server serves the bundle under any base path: every URL is relative
// and index.html carries <base href="%LOCATE64_BASE_HREF%">.
export default defineConfig({
  base: "./",
  plugins: [
    svelte(),
    {
      // The Server writes the base path into index.html; the dev server serves it at the root.
      name: "dev-base-href",
      apply: "serve",
      transformIndexHtml: (html) => html.replace("%LOCATE64_BASE_HREF%", "/"),
    },
  ],
  // The Worker of local search is an ES module (it imports the wasm glue).
  worker: { format: "es" },
  build: {
    // The CSP forbids inline scripts, styles and data: URLs.
    assetsInlineLimit: 0,
    modulePreload: { polyfill: false },
    cssCodeSplit: false,
    target: "es2022",
  },
  test: {
    environment: "jsdom",
    include: ["tests/**/*.test.ts"],
    setupFiles: ["tests/setup.ts"],
  },
  resolve: process.env.VITEST ? { conditions: ["browser"] } : {},
});
