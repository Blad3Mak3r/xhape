// The Slint UI keeps its English in `@tr("key" => "English")` and its Spanish in the gettext catalogue
// (msgctxt = key, msgid = the English). Nothing generates the catalogue any more, so this keeps the two
// in step: every message of the UI has a Spanish entry whose msgid is the same English.

import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const crate = join(root, "src-tauri/crates/xhape-ui");

function slintFiles(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return name === "spike" ? [] : slintFiles(path);
    return name.endsWith(".slint") ? [path] : [];
  });
}

const unescape = (text) => text.replace(/\\(["\\n])/g, (_, c) => (c === "n" ? "\n" : c));

function messages() {
  const found = new Map();
  const re = /@tr\(\s*"((?:[^"\\]|\\.)*)"\s*=>\s*"((?:[^"\\]|\\.)*)"/g;
  for (const file of slintFiles(join(crate, "ui"))) {
    for (const [, key, english] of readFileSync(file, "utf8").matchAll(re)) {
      found.set(unescape(key), { english: unescape(english), file });
    }
  }
  return found;
}

function catalogue() {
  const text = readFileSync(join(crate, "translations/es/LC_MESSAGES/xhape-ui.po"), "utf8");
  const entries = new Map();
  const re = /msgctxt "((?:[^"\\]|\\.)*)"\s*\nmsgid "((?:[^"\\]|\\.)*)"\s*\nmsgstr "((?:[^"\\]|\\.)*)"/g;
  for (const [, key, msgid, msgstr] of text.matchAll(re)) {
    entries.set(unescape(key), { msgid: unescape(msgid), msgstr: unescape(msgstr) });
  }
  return entries;
}

test("every message of the UI is in the Spanish catalogue with the same English", () => {
  const po = catalogue();
  const missing = [];
  const stale = [];
  for (const [key, { english, file }] of messages()) {
    const entry = po.get(key);
    if (!entry) missing.push(key);
    else if (entry.msgid !== english) stale.push(`${key}: ${file.replace(root, "")} says "${english}", the catalogue "${entry.msgid}"`);
  }
  assert.deepEqual(missing, [], "add these to translations/es/LC_MESSAGES/xhape-ui.po");
  assert.deepEqual(stale, [], "the English of the .slint and the msgid of the catalogue differ");
});

test("no message of the catalogue is left untranslated", () => {
  const empty = [...catalogue()].filter(([, entry]) => entry.msgstr.trim() === "").map(([key]) => key);
  assert.deepEqual(empty, []);
});
