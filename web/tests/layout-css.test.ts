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

it("lays a phone on its side out in three short bands around the results", () => {
  const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
  const platform = readFileSync(join(process.cwd(), "src/lib/platform.ts"), "utf8");
  // a short touch screen is a phone too, whatever its width
  expect(platform).toMatch(/PHONE_QUERY = `\(max-width: \$\{PHONE_MAX_WIDTH_PX\}px\), \(max-height: \$\{PHONE_MAX_HEIGHT_PX\}px\) and \(pointer: coarse\)`/);
  const short = css.match(/@media \(max-height: 500px\) and \(pointer: coarse\) \{([\s\S]*?)\n\}/)![1];
  // menu bar beside the header, toolbar beside the chips, status bar beside the Action bar
  expect(short).toMatch(/\.phone > \.underlay\s*\{[^}]*display:\s*grid[^}]*grid-template-areas:\s*"menu header header"\s*"toolbar toolbar chips"\s*"body body body"\s*"status actions actions"/);
  for (const [sel, area] of [["menu-bar", "menu"], ["app-header", "header"], ["toolbar", "toolbar"], ["chip-row", "chips"], ["body", "body"], ["status-bar", "status"], ["action-bar", "actions"]]) {
    expect(short).toMatch(new RegExp(`\\.phone \\.${sel}\\s*\\{[^}]*grid-area:\\s*${area}`));
  }
  // the bars sit side by side: nothing is left for the notices to clear above the Action bar
  expect(short).toMatch(/:root\s*\{[^}]*--status-h:\s*0px/);
  // the notch of a phone on its side covers none of it
  expect(css).toMatch(/\.phone\.window-layout\s*\{[^}]*padding-left:\s*env\(safe-area-inset-left\)[^}]*padding-right:\s*env\(safe-area-inset-right\)/);
});

it("keeps the Viewer inside the window, however long the file name", () => {
  const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
  // an `auto` column grows to the unwrapped title's width (the title ellipsizes only inside it): the whole
  // Viewer, its stage and the video then spill past a phone's edges
  const viewer = css.match(/\n\.viewer\s*\{([^}]*)\}/)![1];
  expect(viewer).toMatch(/grid-template-columns:\s*minmax\(0,\s*1fr\)/);
  expect(viewer).toMatch(/grid-template-rows:\s*auto minmax\(0,\s*1fr\)/);
});
