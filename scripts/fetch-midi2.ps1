# Downloads Microsoft's preview of the Windows MIDI Services API (Windows.Devices.Midi2.dll and .pri) into midi2. With it Xhape has
# a MIDI port of its own on Windows 11 25H2 and later (crates/xhape-midi2). Without it, or on an older Windows, Xhape runs and
# has no such port. The installer ships it (crates/xhape-ui/Packager.toml). See docs/releasing.md before raising the version.
#
#   pwsh scripts/fetch-midi2.ps1
$ErrorActionPreference = 'Stop'

$tag = 'inbox-preview-15'
$asset = 'Windows.Devices.Midi2.0.99.107-preview.15.nupkg'
$sha256 = '267a321f3d07ab4c6702684c674cf001f4198a91cc73d5d061dd03f160ff5c3f'
$target = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\midi2'))
$arch = if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64') { 'win-arm64' } else { 'win-x64' }

# The version is in the folder, so that a folder left by another one is downloaded again.
$stamp = Join-Path $target 'version.txt'
if (-not (Test-Path $stamp) -or (Get-Content $stamp -Raw).Trim() -ne "$asset $arch") {
  $temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
  $zip = Join-Path $temp "$asset.zip"
  Invoke-WebRequest "https://github.com/microsoft/MIDI/releases/download/$tag/$asset" -OutFile $zip
  if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $sha256) { throw "$asset does not match its checksum" }
  $unzipped = Join-Path $temp 'midi2'
  Expand-Archive $zip -DestinationPath $unzipped -Force
  if (Test-Path $target) { Remove-Item $target -Recurse -Force }
  New-Item $target -ItemType Directory | Out-Null
  foreach ($file in 'Windows.Devices.Midi2.dll', 'Windows.Devices.Midi2.pri') {
    Copy-Item (Join-Path $unzipped "runtimes\$arch\native\$file") $target
  }
  foreach ($licence in @{ 'LICENSE' = 'LICENSE.txt'; 'NOTICE.md' = 'NOTICE.md' }.GetEnumerator()) {
    Invoke-WebRequest "https://raw.githubusercontent.com/microsoft/MIDI/$tag/$($licence.Key)" -OutFile (Join-Path $target $licence.Value)
  }
  "$asset $arch" | Out-File $stamp -Encoding utf8
  Remove-Item $zip, $unzipped -Recurse -Force
}

Write-Host "The Windows MIDI Services API is in $target."
