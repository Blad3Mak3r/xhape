import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { THEME, block, cssColours, oklchToHex } from "./oklch-to-srgb.mjs";

test("oklch converts to sRGB", () => {
  assert.equal(oklchToHex("oklch(1 0 0)"), "#ffffff");
  assert.equal(oklchToHex("oklch(0 0 0)"), "#000000");
  assert.equal(oklchToHex("oklch(0.628 0.2577 29.23)"), "#ff0000");
  assert.equal(oklchToHex("oklch(1 0 0 / 0.5)"), "#ffffff80");
});

test("the Slint theme carries every colour of the CSS", () => {
  const slint = readFileSync(THEME, "utf8");
  const colours = cssColours();
  assert.ok(colours.size >= 30);
  for (const [name, hex] of colours) {
    assert.ok(slint.includes(`out property <color> ${name}: ${hex};`), `${name} should be ${hex} in theme.slint (npm run theme:slint)`);
  }
  assert.ok(slint.includes(block()), "the generated block is current (npm run theme:slint)");
});
