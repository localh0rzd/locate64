import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, it } from "vitest";

// The tab icon is the app icon (native-ui-overhaul/15): index.html links it
// relative to <base>, and the file ships from web/public.
it("index.html links the favicon and it is the app icon picture", () => {
  const html = readFileSync(join(process.cwd(), "index.html"), "utf8");
  expect(html).toMatch(/<link rel="icon" type="image\/svg\+xml" href="\.\/favicon\.svg"/);
  const favicon = readFileSync(join(process.cwd(), "public/favicon.svg"), "utf8");
  const source = readFileSync(join(process.cwd(), "../packaging/linux/locate64.svg"), "utf8");
  expect(favicon).toBe(source);
});
