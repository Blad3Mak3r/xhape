# Downloads the FFmpeg build that Xhape links and ships on Windows into ffmpeg: a shared
# LGPL build with headers, import libraries and DLLs. Building needs FFMPEG_DIR pointing there; the
# installer takes the DLLs and the licence from it (crates/xhape-ui/Packager.toml).
#
#   pwsh scripts/fetch-ffmpeg.ps1
#   $env:FFMPEG_DIR = "$PWD\ffmpeg"
$ErrorActionPreference = 'Stop'

$name = 'ffmpeg-n9.1-latest-win64-lgpl-shared-9.1'
# Its library: a folder left by another version is downloaded again.
$library = 'avcodec-63.dll'
# The `latest` release loses its files while it is published again: then this build of a month's end, which is kept.
# TODO: name the 9.1 build of the end of December 2026 once it is out. No older one is kept.
$pinned = 'autobuild-2026-11-30-12-45/ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1'
$target = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\ffmpeg'))

if (-not (Test-Path (Join-Path $target "bin\$library")) -or
    -not (Test-Path (Join-Path $target 'include\libavutil\avutil.h')) -or
    -not (Test-Path (Join-Path $target 'lib\avutil.lib'))) {
  $temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
  $zip = Join-Path $temp "$name.zip"
  $releases = 'https://github.com/BtbN/FFmpeg-Builds/releases/download'
  try {
    Invoke-WebRequest "$releases/latest/$name.zip" -OutFile $zip
  } catch {
    Write-Host "The latest FFmpeg build cannot be downloaded ($_). Using $pinned."
    Invoke-WebRequest "$releases/$pinned.zip" -OutFile $zip
    $name = Split-Path $pinned -Leaf
  }
  Expand-Archive $zip -DestinationPath $temp -Force
  if (Test-Path $target) {
    Remove-Item $target -Recurse -Force
    # Cargo only looks at the path of the folder, and would keep the bindings of the other version.
    if (-not $env:GITHUB_ENV) {
      foreach ($cargoProfile in 'dev', 'release', 'optimized') {
        cargo clean --manifest-path (Join-Path $PSScriptRoot '..\Cargo.toml') -p ffmpeg-sys-next --profile $cargoProfile
        if ($LASTEXITCODE -ne 0) { throw "cargo clean failed: delete the target folder before building." }
      }
    }
  }
  Move-Item (Join-Path $temp $name) $target
  Remove-Item $zip
}

if ($env:GITHUB_ENV) {
  "FFMPEG_DIR=$target" | Out-File -FilePath $env:GITHUB_ENV -Append -Encoding utf8
  # Part of the key of the Rust caches, whose bindings are those of one version.
  $version = (Get-Item (Join-Path $target 'bin\avcodec-*.dll')).BaseName
  "FFMPEG_CACHE_KEY=$version" | Out-File -FilePath $env:GITHUB_ENV -Append -Encoding utf8
  Join-Path $target 'bin' | Out-File -FilePath $env:GITHUB_PATH -Append -Encoding utf8
} else {
  Write-Host "FFmpeg is in $target. Before building, set:"
  Write-Host "  `$env:FFMPEG_DIR = '$target'"
}
