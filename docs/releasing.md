# Releasing and automatic updates

Xhape is published as a GitHub Release of [Blad3Mak3r/xhape](https://github.com/Blad3Mak3r/xhape). The installed app
checks that Release for a newer version and can install it (About Xhape > Check for updates). What is found, refused (never while the transport plays) and installed is `xhape_app::update`; `xhape-ui/src/updater.rs` implements its `Updater` trait with `cargo-packager-updater`.

With **Preferences > General > Check for updates automatically** (off by default, saved on the computer), the launcher
makes the same check before a show opens, when the computer has a network. A release found stops there with **Update** and
**Continue**. A check that fails or takes more than five seconds is logged and the show opens as usual. A copy installed
from a `deb` or `rpm` package cannot replace itself, so it is never offered one: its package manager updates it.

## One-time setup

The updater only installs files signed with the project's key. The public half is the `PUBKEY` constant in
`crates/xhape-ui/src/updater.rs`; the private half is a repository secret.

1. If you need a new key pair: `cargo packager signer generate --path ~/.xhape/release.key`. Put the printed public key in
   `PUBKEY`. Never commit the private key. **Losing it, or replacing it, means installed apps can no longer
   update to new releases.**
2. In the repository, Settings > Secrets and variables > Actions, add:
   - `TAURI_SIGNING_PRIVATE_KEY`: the content of the private key file (the name is kept from the earlier app).
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: its password (an empty secret if the key has none).
3. The release workflow pushes the version commit to `main` with the workflow token, so `main` must allow that (no
   branch protection that requires a pull request for everyone, or an exception for GitHub Actions). The workflow also
   needs Settings > Actions > General > Workflow permissions set to *Read and write*.
4. For the changelog, add the secret `COPILOT_GITHUB_TOKEN`: a [fine-grained personal access token](https://github.com/settings/personal-access-tokens/new)
   whose resource owner is your own account, with *Public repositories* access and only the account permission **Copilot Requests**.
   It spends the credits of that account's Copilot plan; Copilot Free is enough to sign in. The token expires on the date you choose: replace the secret then.

## Publishing a version

Actions > **Release** > Run workflow (from `main`):

| Input | |
| --- | --- |
| `version` | `X.Y.Z`, newer than the current one. Nothing else is accepted: no `v` prefix, no `-beta.1`. |
| `prerelease` | Marks the Release as a pre-release. The updater endpoint is `releases/latest`, which ignores those, so no installed app is offered it. |

The workflow then:

1. **Prepare**: runs `node scripts/set-version.mjs <version>`, which writes the version into `package.json`,
   `package-lock.json`, the Cargo manifests of the crates, `Cargo.lock`,
   the README (the Astro landing imports the root package version at build time), and commits it to `release/vX.Y.Z`. `main` is not touched yet.
2. **Build** on Windows and Linux, from that commit: cargo-packager makes the NSIS installer, the deb and the AppImage, `cargo-generate-rpm` the rpm, and the two the updater installs (NSIS, AppImage) are signed.
3. **Tests**: at the same time, the whole CI (`ci.yml`) on that commit: format, scripts, security advisories, public site, and Clippy and the tests on
   Windows and Linux.
4. **Changelog**: when the tests passed and both builds worked, GitHub Copilot writes the notes from the titles and descriptions of the pull requests merged since the
   previous tag (`scripts/changelog.mjs`, where its instructions are).
5. **Release**: uploads the files and `latest.json` to a *draft* Release with those notes, followed by GitHub's own list of pull requests.
6. **Publish**: moves `main` to the version commit, publishes the Release (this creates the tag
   `vX.Y.Z`) and deletes `release/vX.Y.Z`.

If a test or a build fails, nothing is uploaded and `main` is as it was. When the cause is outside Xhape (a runner or a download that failed), **Re-run failed
jobs** goes on from there. Otherwise fix the cause and run the workflow again with the same version: the branch is
replaced and the draft Release is reused. If `main` got new commits while the builds ran, `publish` refuses to move it;
run the workflow again to build on top of them.

The changelog never stops a release: without the secret, without Copilot credits or without a usable answer, the run shows a warning and the
Release has only the list of pull requests. Nobody reviews the text before it is published, so read it afterwards and correct it with *Edit release*.
A draft that already exists for the version keeps its notes: to publish your own, make a draft Release with the tag `vX.Y.Z` and no files before running
the workflow; to have them written again after a failed run, delete the draft.

The security advisories are those of [RustSec](https://rustsec.org) for the crates in `Cargo.lock` (`cargo deny check advisories`). A new one can stop a release
that changed no dependency: update the crate with `cargo update -p <crate>` or, when there is no fixed version yet, name the advisory in
`ignore` of `deny.toml` with the reason it can wait.

Only the jobs that push or publish can write to the repository. The actions of `release.yml` are pinned to a commit, and
`cargo-packager` and `cargo-generate-rpm` to a version (the same in `package-native.yml`): try a newer one with **Package native** first.

`node scripts/set-version.mjs --check` prints the current version, or lists the files that disagree.

## What the Release holds

| File | For |
| --- | --- |
| `Xhape-Windows-x64-setup.exe` | Windows installer (NSIS). |
| `Xhape-Linux-amd64.deb`, `Xhape-Linux-x86_64.rpm` | Linux packages. |
| `Xhape-Linux-x86_64.AppImage` | Linux, portable. |
| `*.sig` | Signatures of the files the updater downloads. |
| `latest.json` | What the app reads: the newest version and, per platform, the file to download and its signature. |

The workflow checks all seven files before upload and checks the draft's filenames again afterwards.
If a reused draft contains extra assets, remove those extras from the draft and rerun the workflow.

The updater pins each download to `releases/download/vX.Y.Z/` so it matches the signature in that manifest.
The website links to the same filenames under `releases/latest/download/`, which
GitHub always resolves to the newest release, so it never calls the API. The version it shows is the root `package.json` one;
because a push made with `GITHUB_TOKEN` does not trigger workflows, the `publish` job ends by dispatching `pages.yml`
(`gh workflow run`) to redeploy the site. The updater uses the versioned files and their signatures.

Running a newer installer over an installed Xhape updates it in place: it asks nothing about uninstalling (`crates/xhape-ui/packaging/installer.nsi`, the cargo-packager template with that one change). `/S` installs silently.

The Windows installer's sidebar and header pictures are `installer/nsis-*.bmp`, drawn by `python3 branding/installer/nsis-images.py`.

## How each platform updates

- **Windows**: downloads the installer and runs it in passive mode (a progress bar, no questions), then Xhape restarts.
- **Linux AppImage**: replaces the AppImage in place, then Xhape restarts.
- **Linux DEB / RPM**: the app cannot update these. Install the new package with the system's package manager.
- **macOS**: not built yet.

The app refuses to install while the transport is playing, so an update cannot cut the timecode in the middle of a show.

The Linux build runs on `ubuntu-24.04` (pinned), so its binaries need glibc 2.39 or newer. FFmpeg comes with the
packages (`scripts/fetch-ffmpeg.sh`), so they do not depend on the one of the system. To support older distributions, pin an older Ubuntu in `release.yml`, once the
audio crates are checked to build there.

## Packaging and the updater

The native Slint app (`xhape`) is packaged with [cargo-packager](https://docs.rs/cargo-packager), configured in
`crates/xhape-ui/Packager.toml`: NSIS on Windows (with the installer pictures, the FFmpeg and DirectX shader
compiler libraries, the `.xhape` file association), and a deb and an AppImage on Linux (the deb also installs the
`application/x-xhape` MIME type, so a file manager opens `.xhape` files with Xhape). Its `version` is written by
`scripts/set-version.mjs` like every other file.

- Linux: `cargo install cargo-packager cargo-generate-rpm --locked`, then `bash scripts/package-linux.sh` (`--formats deb`, `appimage` or `rpm` for some).
  The script fetches the AppImage tools with a mode the current `appimagetool` accepts, which `cargo-packager` does not.
- Windows: from `crates/xhape-ui`, `cargo packager --release --formats nsis --config Packager.toml`, after
  `scripts/fetch-ffmpeg.ps1`, `scripts/fetch-dxc.ps1`, `scripts/fetch-midi2.ps1` and `scripts/fetch-cutout.ps1`.
- Both: Actions > **Package native** (manual, available once it is on `main`) builds the installers on Windows and Linux and keeps them as artifacts. It publishes and
  signs nothing; it checks the packaging without making a release.

Both systems also carry `cutout/`, what cuts people out of a live input (ONNX Runtime and its WebGPU provider, fetched by
`scripts/fetch-cutout.ps1` or `fetch-cutout.sh`): beside the program on Windows and in `/usr/lib/xhape/cutout` on Linux.
Do not raise their versions without reading `crates/xhape-cutout/model/README.md`.

What is installed on Windows (Linux has FFmpeg, `cutout/` and `licenses/` in `/usr/lib/xhape`):

| Where | What |
| --- | --- |
| beside `xhape.exe` | FFmpeg, which the program links and Windows looks for only there, and the one DirectX shader compiler (`dxcompiler.dll`, `dxil.dll`), shared by the video outputs and `cutout/`. |
| beside `xhape.exe`, from Windows 11 25H2 | `Windows.Devices.Midi2.dll` and `.pri`, the preview of the Windows MIDI Services API. |
| `cutout/` | ONNX Runtime and its WebGPU provider. |
| `licenses/` | The licence of Xhape and of each library, in a file named after it. |

A library added to the installer brings its licence to `licenses/`. When a file moves or goes, delete the old one in
`packaging/installer.nsi` too: an update installs over the older version.

### The preview of Windows MIDI Services

Xhape's own MIDI port on Windows (`crates/xhape-midi2`) needs an API that Windows does not bring yet. Microsoft lets programs
ship its preview, under the terms in the notes of
[In-box Preview 11](https://github.com/microsoft/MIDI/releases/tag/inbox-preview-11), which Xhape has accepted:

- Keep up with the later previews: raise the version and the checksum in `scripts/fetch-midi2.ps1`.
- Tell people that a preview is in use. About Xhape and the [remote control guide](remote-control.md#midi) do.
- Do not ship it before Windows 11 25H2. `packaging/installer.nsi` leaves it out and `xhape-midi2` does not use it.
- Report its bugs in [microsoft/MIDI](https://github.com/microsoft/MIDI/issues).
- Once Windows has the API, build against it, take the library out of the installer (deleting it in `installer.nsi`), and ask
  people to update.

`crates/xhape-midi2/src/bindings.rs` is written by `windows-bindgen`; `crates/xhape-midi2/README.md` says how.

cargo-packager has no RPM format, so the rpm is built by `cargo-generate-rpm` from `[package.metadata.generate-rpm]` in
`xhape-ui/Cargo.toml` (binary, FFmpeg, desktop entry, MIME type, icon). The library dependencies are found from the binary,
leaving out the FFmpeg that the package carries (`packaging/rpm-requires.sh`).

The native updater is `xhape-ui/src/updater.rs` (`cargo-packager-updater`). It reads the same endpoint
(`releases/latest/download/latest.json`) and checks signatures with the minisign public key the earlier Tauri app carried, so
installed copies update across the switch. Windows downloads the NSIS installer and runs it passively; an AppImage replaces
itself and starts again; a deb copy is updated by the package manager, and says so. It refuses to install while the
transport plays, as before.

The native updater reads a slightly different `latest.json`: each platform needs a `format` (`nsis` or `appimage`), and an
entry it does not know (a deb, an rpm) makes it refuse the whole file. `node scripts/latest-json.mjs` writes it from the version, the download URLs and the `.sig` files:

```sh
node scripts/latest-json.mjs --version 0.8.0 --notes "What changed" \
  --platform linux-x86_64=https://github.com/Blad3Mak3r/xhape/releases/download/v0.8.0/Xhape-Linux-x86_64.AppImage,Xhape-Linux-x86_64.AppImage.sig,appimage \
  --platform windows-x86_64=https://github.com/Blad3Mak3r/xhape/releases/download/v0.8.0/Xhape-Windows-x64-setup.exe,Xhape-Windows-x64-setup.exe.sig,nsis > latest.json
```

The `.sig` files come from `cargo packager signer sign <file> -k <private key>` (or the `CARGO_PACKAGER_SIGN_PRIVATE_KEY`
variable). It writes the same format as the earlier `tauri signer` did, so the existing `TAURI_SIGNING_PRIVATE_KEY` secret is the key to use;
that has not been tried with the real key. With a throwaway key, a signed file was downloaded, verified and put in place
from a local server.
