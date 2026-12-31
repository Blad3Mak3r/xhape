# Downloads Microsoft's DirectX Shader Compiler (dxcompiler.dll and dxil.dll) into dxc. wgpu's
# DX12 backend compiles shaders with the old FXC unless it finds dxcompiler.dll next to the executable,
# and FXC took seconds for the pipelines of each output screen where DXC takes milliseconds. Without the
# DLLs Xhape still runs, on FXC, but cuts nobody out of a live input: the WebGPU provider of fetch-cutout.ps1
# uses them too. The installer ships them (crates/xhape-ui/Packager.toml).
#
#   pwsh scripts/fetch-dxc.ps1
$ErrorActionPreference = 'Stop'

$tag = 'v1.10.2611'
$asset = 'dxc_2026_11_26.zip'
$sha256 = 'c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113'
$target = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\dxc'))

# Which one the folder holds: one left by another version is downloaded again.
$marker = Join-Path $target 'version.txt'

if (-not (Test-Path (Join-Path $target 'dxcompiler.dll')) -or
    -not (Test-Path $marker) -or (Get-Content $marker) -ne $tag) {
  $temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
  $zip = Join-Path $temp $asset
  Invoke-WebRequest "https://github.com/microsoft/DirectXShaderCompiler/releases/download/$tag/$asset" -OutFile $zip
  if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $sha256) { throw "$asset does not match its checksum" }
  $unzipped = Join-Path $temp 'dxc'
  Expand-Archive $zip -DestinationPath $unzipped -Force
  if (Test-Path $target) { Remove-Item $target -Recurse -Force }
  New-Item $target -ItemType Directory | Out-Null
  foreach ($file in 'bin\x64\dxcompiler.dll', 'bin\x64\dxil.dll', 'LICENSE-LLVM.txt', 'LICENSE-MS.txt') {
    Copy-Item (Join-Path $unzipped $file) $target
  }
  Set-Content $marker $tag
  Remove-Item $zip, $unzipped -Recurse -Force
}

Write-Host "DXC is in $target."
