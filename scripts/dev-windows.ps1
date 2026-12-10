# Run the native Slint app on Windows from any working directory.
# Requires PowerShell 7, Rust stable (MSVC x64), Visual Studio C++ tools and LLVM.
# Usage: pwsh -File scripts/dev-windows.ps1 [-Configuration Debug] [-CheckOnly]
#Requires -Version 7.0

param(
    [ValidateSet('Debug', 'Release')]
    [string]$Configuration = 'Release',
    [switch]$CheckOnly
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) {
    throw 'This script is for Windows. Run Cargo directly on Linux.'
}

$root = Split-Path -Parent $PSScriptRoot

# Find an installation with the C++ workload, even from a regular or x86 shell.
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path -LiteralPath $vswhere)) {
    throw 'Visual Studio Installer not found. Install Visual Studio 2022 or newer with Desktop development with C++.'
}
$vsPath = & $vswhere -latest -products '*' -version '[17.0,)' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if ($LASTEXITCODE -ne 0 -or -not $vsPath) {
    throw 'MSVC not found. Install Desktop development with C++ and the Windows SDK in Visual Studio Installer.'
}
& (Join-Path $vsPath 'Common7\Tools\Launch-VsDevShell.ps1') -Arch amd64 -HostArch amd64 -SkipAutomaticLocation

if (-not $env:VCToolsInstallDir -or -not $env:VCINSTALLDIR -or
    $env:VSCMD_ARG_TGT_ARCH -notin @('x64', 'amd64') -or
    -not (Test-Path (Join-Path $env:VCToolsInstallDir 'include\excpt.h'))) {
    throw 'The MSVC x64 environment is incomplete (excpt.h or compiler tools missing). Repair the C++ workload in Visual Studio Installer.'
}
if (-not $env:WindowsSdkDir -or -not $env:WindowsSDKVersion -or
    -not (Test-Path (Join-Path $env:WindowsSdkDir "Include\$env:WindowsSDKVersion\um\windows.h")) -or
    -not (Test-Path (Join-Path $env:WindowsSdkDir "Lib\$env:WindowsSDKVersion\um\x64\kernel32.lib"))) {
    throw 'The Windows SDK headers or x64 libraries are missing. Install the Windows SDK in Visual Studio Installer.'
}

# Prefer a valid user-provided LLVM directory, then the standalone and VS installations.
$clangDirs = @(
    $env:LIBCLANG_PATH
    (Join-Path $env:ProgramFiles 'LLVM\bin')
    (Join-Path $vsPath 'VC\Tools\Llvm\x64\bin')
    (Join-Path $vsPath 'VC\Tools\Llvm\bin')
)
$env:LIBCLANG_PATH = $clangDirs | Where-Object {
    $_ -and (Test-Path (Join-Path $_ 'libclang.dll'))
} | Select-Object -First 1
if (-not $env:LIBCLANG_PATH) {
    throw 'libclang.dll not found. Install 64-bit LLVM or set LIBCLANG_PATH to its bin directory.'
}

foreach ($tool in @('cargo', 'rustup', 'cl.exe', 'link.exe', 'cmake')) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        throw "$tool not found. Install Rust stable and the Visual Studio C++ and CMake tools."
    }
}
$toolchain = 'stable-x86_64-pc-windows-msvc'
& rustup run $toolchain rustc --version
if ($LASTEXITCODE -ne 0) {
    throw "Install the Rust toolchain with: rustup toolchain install $toolchain"
}

# Bindgen needs both the Windows SDK and MSVC headers, including paths with spaces.
$env:BINDGEN_EXTRA_CLANG_ARGS = (
    $env:INCLUDE -split ';' |
    Where-Object { $_ -and (Test-Path -LiteralPath $_) } |
    ForEach-Object { '-I"' + $_.TrimEnd('\') + '"' }
) -join ' '
# Target-specific settings take precedence over the generic Bindgen variable.
[Environment]::SetEnvironmentVariable('BINDGEN_EXTRA_CLANG_ARGS_x86_64-pc-windows-msvc', $env:BINDGEN_EXTRA_CLANG_ARGS, 'Process')
$env:BINDGEN_EXTRA_CLANG_ARGS_x86_64_pc_windows_msvc = $env:BINDGEN_EXTRA_CLANG_ARGS

# Use the repository's shared FFmpeg build, not a stale global FFMPEG_DIR.
& (Join-Path $PSScriptRoot 'fetch-ffmpeg.ps1')
$env:FFMPEG_DIR = Join-Path $root 'src-tauri\ffmpeg'
foreach ($file in @('include\libavutil\avutil.h', 'lib\avutil.lib', 'bin\avcodec-*.dll')) {
    if (-not (Test-Path (Join-Path $env:FFMPEG_DIR $file))) {
        throw "FFmpeg development files are missing: $file. Check the FFmpeg download."
    }
}
$env:PATH = "$(Join-Path $env:FFMPEG_DIR 'bin');$env:PATH"

Write-Host "MSVC: $env:VCToolsInstallDir ($env:VSCMD_ARG_TGT_ARCH)"
Write-Host "Windows SDK: $env:WindowsSDKVersion"
Write-Host "LLVM: $env:LIBCLANG_PATH"
Write-Host "FFmpeg: $env:FFMPEG_DIR"

if ($CheckOnly) {
    Write-Host 'Windows development prerequisites are ready.'
    return
}

$cargoArgs = @("+$toolchain", 'run', '-p', 'xhape-ui', '--bin', 'xhape-slint')
if ($Configuration -eq 'Release') {
    $cargoArgs += '--release'
}

Push-Location (Join-Path $root 'src-tauri')
try {
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
} finally {
    Pop-Location
}
