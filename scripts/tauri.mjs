// Keep the Windows build tied to the SDK bundled by Xhape, not a global FFmpeg installation.
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join, delimiter } from 'node:path';

const root = fileURLToPath(new URL('../', import.meta.url));
const args = process.argv.slice(2);
const env = { ...process.env };

if (process.platform === 'win32' && ['dev', 'build'].includes(args[0])) {
  const sdk = join(root, 'src-tauri', 'ffmpeg');
  const sdkReady = () => existsSync(join(sdk, 'include', 'libavutil', 'avutil.h')) &&
    existsSync(join(sdk, 'lib', 'avutil.lib'));
  if (!sdkReady()) {
    const fetch = spawnSync('pwsh', ['-NoProfile', '-File', join(root, 'scripts', 'fetch-ffmpeg.ps1')], {
      cwd: root, stdio: 'inherit',
    });
    if (fetch.error) throw fetch.error;
    if (fetch.status !== 0) process.exit(fetch.status ?? 1);
  }
  if (!sdkReady()) {
    throw new Error('Xhape FFmpeg SDK is incomplete');
  }
  env.FFMPEG_DIR = sdk;
  const pathKey = Object.keys(env).find(key => key.toLowerCase() === 'path') ?? 'Path';
  env[pathKey] = join(sdk, 'bin') + delimiter + (env[pathKey] ?? '');
}

const cliDir = join(root, 'node_modules', '@tauri-apps', 'cli');
const manifest = JSON.parse(readFileSync(join(cliDir, 'package.json'), 'utf8'));
const cli = join(cliDir, typeof manifest.bin === 'string' ? manifest.bin : manifest.bin.tauri);
const result = spawnSync(process.execPath, [cli, ...args], { cwd: root, env, stdio: 'inherit' });
if (result.error) throw result.error;
process.exit(result.status ?? 1);
