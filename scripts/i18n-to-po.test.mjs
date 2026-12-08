// Run with `npm test`. The Slint catalogue must follow the message tables.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { en } from "../src/i18n/en.ts";
import { es } from "../src/i18n/es.ts";
import { buildPo, poPath } from "./i18n-to-po.mjs";

test("every key has English and Spanish text", () => {
  assert.deepEqual(Object.keys(es).sort(), Object.keys(en).sort());
});

test("the committed catalogue is up to date", () => {
  assert.equal(readFileSync(poPath, "utf8"), buildPo(en, es), "run `npm run i18n:po`");
});

test("placeholders become positional and text is escaped", () => {
  const po = buildPo(
    { a: 'Say "{who}" {n} \\ {x}\nnow {who}', b: "{{" },
    { a: "{n} {who}", b: "x" },
  );
  assert.match(po, /msgid "Say \\"\{0\}\\" \{1\} \\\\ \{2\}\\nnow \{0\}"/);
  assert.match(po, /msgstr "\{1\} \{0\}"/);
  assert.match(po, /msgid "\{\{\{\{"/);
});
