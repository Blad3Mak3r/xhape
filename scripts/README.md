# Bare-metal development and validation

The native Slint workspace lives in `src-tauri/`. Run commands from the repository root.
These scripts target Debian 13 / Ubuntu 24.04 or compatible newer apt-based distributions (Windows
cross-builds and KVM instructions target x86_64). Install as a regular user; only apt uses sudo.
Optional packages may require the distribution's additional package repositories (Ubuntu Universe).

## Native Linux

```bash
./scripts/setup-linux.sh
source "${CARGO_HOME:-$HOME/.cargo}/env"  # if Rust is not already on PATH
./scripts/dev-linux.sh --check-only
./scripts/dev-linux.sh
```

For fast checks in a terminal session, no display is needed:

```bash
cd src-tauri
cargo fmt --all --check
CARGO_PROFILE_DEV_DEBUG=0 cargo clippy --workspace --exclude xhape-desktop --all-targets -- -D warnings
CARGO_PROFILE_TEST_DEBUG=0 cargo test --workspace --exclude xhape-desktop
cargo build -p xhape-ui --bin xhape-slint
```

For repeated builds, optionally set `RUSTC_WRAPPER=sccache` after installing the visual tools below.
Keep separate worktrees/target directories for concurrent edits; do not share mutable project files.

## Real windows without a physical display

```bash
./scripts/setup-linux-visual.sh
./scripts/visual-linux.sh x11
```

The second command opens a shell on a private Xvfb desktop with an isolated D-Bus session and
Openbox window manager. Within that shell, build first and run the executable directly so its PID
can be cleaned up reliably:

```bash
cargo build --manifest-path src-tauri/Cargo.toml -p xhape-ui --bin xhape-slint
./src-tauri/target/debug/xhape-slint &
app=$!
trap 'kill "$app" 2>/dev/null || true; wait "$app" 2>/dev/null || true' EXIT
timeout 120 xdotool search --sync --onlyvisible --name Xhape
xdotool getwindowfocus getwindowname
import -window root /tmp/xhape-x11.png
# Use xdotool mousemove, click, key, etc. to exercise the real app.
exit
```

Use `timeout` around window searches in automated checks. The command can also be supplied directly, e.g.
`./scripts/visual-linux.sh x11 xdpyinfo`.

For Wayland, run `./scripts/visual-linux.sh wayland`. It nests Weston inside Xvfb, so the compositor's
window can be captured and driven from the outer X11 session. Start Xhape with
`env -u DISPLAY ./scripts/dev-linux.sh --debug` to ensure the app cannot fall back to X11.
Keep DISPLAY in the shell for xdotool and screenshot capture; input is sent to the Weston window,
not directly to Wayland surfaces. This is native Wayland protocol testing, not Xwayland. To inspect
a failure, preserve the application log/screenshots before leaving the temporary session.

These are real application windows, but the virtual desktop uses software rendering where available,
temporary XDG config/data/cache/state and a private runtime directory. It does not expose the normal
PipeWire session automatically, does not validate real audio/MIDI hardware or GPU performance, and is
not a security sandbox. Never use global input automation against the user's active desktop.
For deterministic component-level rendering, also run the existing Slint headless tests.

## Windows cross-build and Wine (experimental)

Review the [Microsoft SDK terms](https://go.microsoft.com/fwlink/?LinkId=2086102) before
downloading or using its SDK via [cargo-xwin](https://github.com/rust-cross/cargo-xwin).

```bash
./scripts/setup-windows-cross.sh --cache-sdk
./scripts/windows-cross.sh check
./scripts/windows-cross.sh build --release
./scripts/visual-linux.sh x11 ./scripts/windows-cross.sh test
./scripts/visual-linux.sh x11 ./scripts/windows-cross.sh test -p xhape-ui
./scripts/visual-linux.sh x11 ./scripts/windows-cross.sh run --release
```

The setup installs Wine64, LLVM/clang-cl/lld, CMake/Ninja, cargo-xwin and the stable
`x86_64-pc-windows-msvc` target. Omitting `--cache-sdk` defers the Microsoft SDK download
until the first cross-build. The Windows FFmpeg SDK version is read from the existing
`fetch-ffmpeg.ps1` and downloaded to ignored workspace target storage; it never replaces
the Linux system FFmpeg. Cross artifacts live in `src-tauri/target/windows-cross/`.
The Microsoft SDK cache persists across virtual desktops. Wine uses its own prefix in `src-tauri/target/xhape-wine/` (override via XHAPE_WINEPREFIX).
The wrapper provides Wine with the matching FFmpeg DLL path when executing tests or the app.

If cross-compilation is blocked, copy a native Windows build and its matching DLLs into one
directory, then test it independently:

```bash
./scripts/visual-linux.sh x11 ./scripts/dev-windows-wine.sh /path/to/xhape-slint.exe
```

MSVC runtime DLLs must also be available in the prefix or next to the executable if needed.
DXC DLLs from the existing Windows fetcher may be placed beside the executable; no third-party
graphics translation layer or redistributable is installed automatically.

Cross-compilation of the complete workspace has not yet been verified. In particular,
ffmpeg-sys-next runs a C header feature probe on the host, ASIO uses bindgen and the vendored
SDK, Ableton Link builds C++ through CMake, and the UI embeds a Windows resource. Do not silently
disable these features or substitute Linux FFmpeg headers to force a successful build.
Wine's Win32, graphics, ASIO/WASAPI, hardware decoding and drag-and-drop behavior differs
from Windows. A Wine result must be labelled as such; use Windows CI or a Windows guest
for authoritative platform checks.

## Windows guest (optional, real OS)

```bash
./scripts/setup-windows-vm.sh
virt-manager
```

The host setup installs QEMU/KVM, libvirt, virt-install/virt-manager, OVMF and software TPM.
It checks /dev/kvm and access to qemu:///system; it does not change user groups, create a VM,
download Windows, configure GPU passthrough or alter the host firewall.

In virt-manager, create a Windows 11 guest using an official installation ISO and your license,
UEFI/OVMF and TPM 2.0. Use a private NAT network; install the required VirtIO drivers from a
trusted source. On a 32 GB development machine, a starting allocation of 8 GB RAM, 4–6 vCPUs
and a thin-provisioned 100 GB disk leaves resources for the host. Adjust for compilation load.

Inside Windows, install Git, PowerShell 7, Rust stable x64 MSVC, Visual Studio C++ Build Tools
with the Windows SDK/CMake and LLVM as described in the root README. Clone the repository,
check out the same commit, then run in PowerShell:

```powershell
pwsh -File scripts/dev-windows.ps1 -CheckOnly
pwsh -File scripts/fetch-dxc.ps1
pwsh -File scripts/dev-windows.ps1 -Action Build
pwsh -File scripts/dev-windows.ps1 -Action Test
pwsh -File scripts/dev-windows.ps1
```

The Test and Clippy actions match Native CI and run without launching the desktop. Install rustfmt
and Clippy with `rustup component add --toolchain stable-x86_64-pc-windows-msvc rustfmt clippy` if missing.
Run and Build default to `-Configuration Optimized` for incremental builds with release-level optimization.
Use `-Configuration Release` for final performance measurements or `-Configuration Debug` for debugging.
For other direct Cargo checks, follow the root README's MSVC/FFmpeg environment instructions.
For repeatable remote checks, optionally enable Windows OpenSSH Server in the guest,
configure key authentication on the private network, and use SSH from Linux:

```bash
ssh windows-dev 'pwsh -NoProfile -File C:/src/xhape/scripts/dev-windows.ps1 -Action Test'
```

Configure the host alias and guest checkout path for your VM. SSH sessions are suitable for
noninteractive builds, not a guarantee of an interactive Windows desktop. Use the VM console
(or an explicitly configured interactive session) to test and capture real windows. GPU
passthrough and physical audio/MIDI/capture hardware need separate configuration; a generic
virtual GPU is not equivalent to a production machine.

## Reporting and cleanup

Use a virtual desktop for isolated Linux interaction, Wine for exploratory Windows execution,
and the existing Windows CI job/VM for native Windows verification. Report the exact target,
backend, command, and checks performed, distinguish test fixtures from actual application
windows, preserve useful screenshots/logs, and stop processes you started. Never mark Windows
validated solely because Linux or Wine checks passed. Do not commit SDKs, prefixes, screenshots,
or credentials.
