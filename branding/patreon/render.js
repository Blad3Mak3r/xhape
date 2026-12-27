// Renders patreon-cover.html to a 2500x625 PNG (default: patreon-cover.png beside it). Run surfaces.py first.
// Needs playwright (with its chromium) resolvable, e.g. NODE_PATH pointing at its node_modules.
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(import.meta.url)("playwright");
const here = path.dirname(fileURLToPath(import.meta.url));
const out = process.argv[2] || path.join(here, "patreon-cover.png");
const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 2500, height: 625 }, deviceScaleFactor: 1 });
await page.goto(pathToFileURL(path.join(here, "patreon-cover.html")).href);
await page.evaluate(() => document.fonts.ready);
await page.screenshot({ path: out });
await browser.close();
