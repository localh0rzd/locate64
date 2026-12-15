import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, it } from "vitest";

// web-ui-polish/11: the notice ("Copied") hangs above the Action bar and the status bar, never over the Action bar's buttons
it("anchors the toast and the page's notice above the Action bar, whatever its height", () => {
  const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
  const toast = css.match(/\n\.toast\s*\{([^}]*)\}/)![1];
  expect(toast).toMatch(/bottom:[^;]*var\(--actions-h\)[^;]*var\(--status-h\)/);
  const banner = css.match(/\n\.underlay > \.notice\.banner\s*\{([^}]*)\}/)![1];
  expect(banner).toMatch(/bottom:[^;]*var\(--actions-h\)[^;]*var\(--status-h\)/);
  // the heights are known outside the window too (the toast lies over dialogs), and the phone's is in them
  expect(css).toMatch(/:root\s*\{[^}]*--actions-h:/);
  // one owner: no other rule declares them
  const outside = css.replace(/:root\s*\{[^}]*\}/g, "");
  expect(outside).not.toMatch(/--(actions|status)-h\s*:/);
  // Database rows: the "Search locally" label has a line of its own, right after the name line
  expect(css).toMatch(/\.source-sub > \.search-locally\s*\{[^}]*flex:\s*1 1 100%/);
  expect(css).toMatch(/\.source-main\s*\{[^}]*min-height:/);
  expect(css).toMatch(/@media \(max-width: 640px\)\s*\{\s*:root\s*\{[^}]*--actions-h:[^;]*safe-area-inset-bottom/);
});

it("hangs the User menu from its button and keeps the dialogs' checkboxes their own size", () => {
  const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
  // opening the Account menu moves nothing in the fixed-height header
  expect(css).toMatch(/\.user-menu > \.menu\s*\{[^}]*position:\s*absolute/);
  // a full-width rule for a dialog's fields leaves checkboxes out (they lay over their labels)
  expect(css).not.toMatch(/\.modal input\s*\{[^}]*width:\s*100%/);
  expect(css).toMatch(/\.modal input:not\(\[type="checkbox"\]\)[^{]*\{[^}]*width:\s*100%/);
  // every wizard step is as tall as the others: its buttons stay put
  expect(css).toMatch(/\.wizard-body\s*\{[^}]*[^-]height:[^}]*overflow:\s*auto/);
});
