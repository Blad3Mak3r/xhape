// The words of the web remote are in crates/xhape-web/pages/words.js: both languages have the same keys, every key that a
// page asks for exists, and the generators are called as the application calls them.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import { words } from "../crates/xhape-web/pages/words.js";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");

test("both languages have the same words", () => {
  assert.deepEqual(Object.keys(words.es).sort(), Object.keys(words.en).sort());
});

test("every word a page asks for exists", () => {
  for (const page of ["app", "camera", "cue", "install", "vj"]) {
    const source = read(`crates/xhape-web/pages/${page}.js`);
    for (const [, key] of source.matchAll(/\b(?:t|legend)\("([^"]+)"/g)) assert.ok(key in words.en, `${page}.js: ${key}`);
  }
});

test("the generators have the names of the application", () => {
  const app = read("crates/xhape-ui/ui/words.slint");
  for (const [, key, name] of app.matchAll(/@tr\("vj\.(generator\.\w+)" => "([^"]*)"\)/g)) {
    assert.equal(words.en[key], name, key);
  }
});
