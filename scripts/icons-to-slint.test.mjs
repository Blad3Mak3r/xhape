import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { UI, component, icons, svg } from "./icons-to-slint.mjs";

test("every icon of the React set is an SVG of the Slint kit", () => {
  const all = icons();
  assert.ok(all.length >= 45);
  for (const [name, body] of all) {
    assert.equal(readFileSync(`${UI}icons/${name}.svg`, "utf8"), svg(body), `${name}.svg is current (npm run icons:slint)`);
  }
  assert.equal(readFileSync(`${UI}widgets/icon.slint`, "utf8"), component(all.map(([name]) => name)), "icon.slint is current (npm run icons:slint)");
});

test("the mute icon has its two states", () => {
  const names = icons().map(([name]) => name);
  assert.ok(names.includes("mute") && names.includes("mute-on"));
});
