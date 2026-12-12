// Writes the gettext catalogue of the Slint UI from the message tables of the web UI.
//
//   node scripts/i18n-to-po.mjs           write the catalogue
//   node scripts/i18n-to-po.mjs --check   fail when the written catalogue is stale
//
// `slint-build` bundles `<dir>/<lang>/LC_MESSAGES/<crate>.po`. Each entry has msgctxt = the key,
// msgid = the English text and msgstr = the Spanish one, so a component writes
// `@tr("menu.open" => "Open…")` with exactly the English text of the key. English is the source
// language of Slint, so only Spanish gets a file.
//
// Placeholders: Slint's `@tr` takes positional arguments (`{0}`, `{1}`), not names. A `{name}` of the
// tables becomes `{n}`, where n is the order of the first appearance of that name in the English
// text; Spanish uses the same numbers, so it may reorder words freely. The component passes the
// arguments in that order: `@tr("welcome.forgetName" => "Remove {0} from the list", name)`.
// A literal brace is doubled, as Slint expects.

import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const dir = join(root, "src-tauri/crates/xhape-ui/translations");
const domain = "xhape-ui";

const escapePo = (text) =>
  text.replace(/\\/g, "\\\\").replace(/"/g, '\\"').replace(/\n/g, "\\n").replace(/\t/g, "\\t");

// `{name}` to `{index}` by the order of `names`; any other brace is doubled.
const positional = (text, names) =>
  text
    .split(/(\{\w+\})/)
    .map((part, i) =>
      i % 2 === 1 ? `{${names.indexOf(part.slice(1, -1))}}` : part.replace(/[{}]/g, "$&$&"),
    )
    .join("");

const namesOf = (text) => [...new Set([...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]))];

/** The text of the Spanish catalogue for the two tables. */
export function buildPo(en, es) {
  const out = [
    'msgid ""',
    'msgstr ""',
    '"Content-Type: text/plain; charset=UTF-8\\n"',
    '"Language: es\\n"',
    "",
  ];
  for (const [key, english] of Object.entries(en)) {
    if (typeof es[key] !== "string") throw new Error(`${key} has no Spanish text`);
    const names = namesOf(english);
    out.push(
      `msgctxt "${escapePo(key)}"`,
      `msgid "${escapePo(positional(english, names))}"`,
      `msgstr "${escapePo(positional(es[key], names))}"`,
      "",
    );
  }
  return out.join("\n");
}

export const poPath = join(dir, "es/LC_MESSAGES", `${domain}.po`);

async function main() {
  const { en } = await import("../src/i18n/en.ts");
  const { es } = await import("../src/i18n/es.ts");
  const po = buildPo(en, es);
  if (process.argv.includes("--check")) {
    let current = "";
    try {
      current = readFileSync(poPath, "utf8");
    } catch {}
    if (current !== po) {
      console.error("The Slint catalogue is stale: run `npm run i18n:po`.");
      process.exit(1);
    }
    return;
  }
  mkdirSync(dirname(poPath), { recursive: true });
  writeFileSync(poPath, po);
  console.log(`${Object.keys(en).length} messages written to ${poPath}`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) await main();
