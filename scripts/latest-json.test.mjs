import assert from "node:assert/strict";
import test from "node:test";
import { buildManifest } from "./latest-json.mjs";

const linux = { target: "linux-x86_64", url: "https://example.test/Xhape.AppImage", signature: "c2ln\n", format: "appimage" };
const windows = { target: "windows-x86_64", url: "https://example.test/Xhape-setup.exe", signature: "c2ln", format: "nsis" };

test("the manifest keeps the fields of the Tauri updater and adds the format", () => {
  const manifest = buildManifest({ version: "0.8.0", notes: "Notes", pubDate: "2026-12-14T10:00:00Z", platforms: [linux, windows] });
  assert.deepEqual(manifest, {
    version: "0.8.0",
    notes: "Notes",
    pub_date: "2026-12-14T10:00:00Z",
    platforms: {
      "linux-x86_64": { url: linux.url, signature: "c2ln", format: "appimage" },
      "windows-x86_64": { url: windows.url, signature: "c2ln", format: "nsis" },
    },
  });
});

test("a manifest the native updater would refuse is not written", () => {
  const base = { version: "0.8.0", platforms: [linux] };
  assert.throws(() => buildManifest({ ...base, version: "v0.8" }), /X\.Y\.Z/);
  assert.throws(() => buildManifest({ ...base, platforms: [] }), /at least one/);
  assert.throws(() => buildManifest({ ...base, platforms: [{ ...linux, format: "deb" }] }), /not a format/);
  assert.throws(() => buildManifest({ ...base, platforms: [{ ...linux, target: "macos-x86_64" }] }), /unknown platform/);
  assert.throws(() => buildManifest({ ...base, platforms: [{ ...linux, url: "http://example.test/a" }] }), /https/);
  assert.throws(() => buildManifest({ ...base, platforms: [{ ...linux, signature: " " }] }), /empty/);
  assert.throws(() => buildManifest({ ...base, platforms: [linux, linux] }), /twice/);
});
