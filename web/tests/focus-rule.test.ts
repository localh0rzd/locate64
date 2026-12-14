import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, it } from "vitest";

// The focus rule (native-ui-overhaul/11): nothing appears because the field has the focus.
// The browser's own clear button of a search field does, and sits beside our "×".
it("hides the browser's clear button of search fields", () => {
  const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
  const rule = css.match(/input\[type="search"\]::-webkit-search-cancel-button\s*\{([^}]*)\}/);
  expect(rule, "a rule for the cancel button").not.toBeNull();
  expect(rule![1]).toMatch(/display:\s*none/);
  expect(rule![1]).toMatch(/appearance:\s*none/);
});

// one rule each: a browser drops a whole selector list when it does not know one of the pseudo-elements
for (const pseudo of ["clear", "reveal"]) {
  it(`hides Edge's own ${pseudo} button, in a rule of its own`, () => {
    const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
    const rule = css.match(new RegExp(`(?:^|\\n)\\s*input::-ms-${pseudo}\\s*\\{([^}]*)\\}`));
    expect(rule, `a rule for ::-ms-${pseudo} alone`).not.toBeNull();
    expect(rule![1]).toMatch(/display:\s*none/);
  });
}

it("gives the URL field the look of the other text fields, and its form a width of its own", () => {
  const css = readFileSync(join(process.cwd(), "src/app.css"), "utf8");
  expect(css).toMatch(/input\[type="url"\][^{]*\{[^}]*border:/);
  expect(css).toMatch(/\.public-url-form\s*\{[^}]*max-width:\s*480px/);
});
