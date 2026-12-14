// Writes the `latest.json` the app reads to find a new release (K2 of plans/slint-migration.md).
//
//   node scripts/latest-json.mjs --version 0.8.0 --notes "What changed" \
//     --platform linux-x86_64=<url>,<file.sig>,appimage \
//     --platform windows-x86_64=<url>,<file.sig>,nsis > latest.json
//
// The file keeps the fields the Tauri updater of installed copies reads (`version`, `notes`,
// `pub_date`, and `url` and `signature` for each platform) and adds the `format` that
// cargo-packager-updater needs. It lists only formats the native updater can install, because that
// updater refuses a manifest that holds an entry it does not know (a deb, for example).
import { readFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

const FORMATS = ["appimage", "nsis"];
const TARGET = /^(linux|windows)-(x86_64|aarch64)$/;

/** The manifest for `version`; each platform is `{ target, url, signature, format }`. */
export function buildManifest({ version, notes = "", pubDate = new Date().toISOString(), platforms }) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error(`the version must be X.Y.Z, got "${version}"`);
  if (!platforms.length) throw new Error("name at least one platform");
  const entries = {};
  for (const { target, url, signature, format } of platforms) {
    if (!TARGET.test(target)) throw new Error(`unknown platform "${target}"`);
    if (!FORMATS.includes(format)) throw new Error(`"${format}" is not a format the updater installs (${FORMATS.join(", ")})`);
    if (!/^https:\/\//.test(url)) throw new Error(`the url of ${target} must be https`);
    if (!signature.trim()) throw new Error(`the signature of ${target} is empty`);
    if (entries[target]) throw new Error(`${target} is listed twice`);
    entries[target] = { url, signature: signature.trim(), format };
  }
  return { version, notes, pub_date: pubDate, platforms: entries };
}

async function main() {
  const { values } = parseArgs({
    options: {
      version: { type: "string" },
      notes: { type: "string", default: "" },
      "pub-date": { type: "string" },
      platform: { type: "string", multiple: true, default: [] },
    },
  });
  const platforms = [];
  for (const spec of values.platform) {
    const [target, rest = ""] = spec.split(/=(.*)/s);
    const [url, sigFile, format] = rest.split(",");
    if (!url || !sigFile || !format) throw new Error(`--platform ${spec}: expected target=url,signature-file,format`);
    platforms.push({ target, url, signature: await readFile(sigFile, "utf8"), format });
  }
  const manifest = buildManifest({ version: values.version ?? "", notes: values.notes, pubDate: values["pub-date"], platforms });
  process.stdout.write(`${JSON.stringify(manifest, null, 2)}\n`);
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((error) => {
    console.error(error.message);
    process.exit(1);
  });
}
