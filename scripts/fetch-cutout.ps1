# Downloads what cuts people out of a live input into cutout: ONNX Runtime and its WebGPU provider.
# Without them Xhape still runs, and shows the input whole. The provider's package has a shader compiler
# too, left out: the provider also looks beside the program, where that of fetch-dxc.ps1 is. The installer ships them (crates/xhape-ui/Packager.toml).
#
#   pwsh scripts/fetch-cutout.ps1
#
# scripts/fetch-cutout.sh does the same on Linux and reads the versions and checksums from here.
# Newer versions of the provider can send usage data to Microsoft from Windows too: see crates/xhape-cutout/model/README.md.
$ErrorActionPreference = 'Stop'

$runtime = 'microsoft.ml.onnxruntime/1.28.0'
$runtimeSha256 = '769d1d3ea8ab6cd69f737c9dd4d4462aa4ad0ccfa106eaf506efc40d7bead5db'
$provider = 'microsoft.ml.onnxruntime.ep.webgpu/0.4.0'
$providerSha256 = 'cc2e093a2eaa760a630d6c3299f015f1dd86885b9eb5877257135308f7c5e923'
$target = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\cutout'))
$native = 'runtimes\win-x64\native'

function Get-Package($package, $sha256, $files, $notices) {
  $id, $version = $package -split '/'
  $temp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
  $zip = Join-Path $temp "$id.$version.zip"
  Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$id/$version/$id.$version.nupkg" -OutFile $zip
  if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $sha256) { throw "$id does not match its checksum" }
  $unzipped = Join-Path $temp "$id.$version"
  Expand-Archive $zip -DestinationPath $unzipped -Force
  foreach ($file in $files) { Copy-Item (Join-Path $unzipped "$native\$file") $target }
  Copy-Item (Join-Path $unzipped 'LICENSE') (Join-Path $target "LICENSE-$notices.txt")
  Copy-Item (Join-Path $unzipped 'ThirdPartyNotices.txt') (Join-Path $target "ThirdPartyNotices-$notices.txt")
  Remove-Item $zip, $unzipped -Recurse -Force
}

if (-not (Test-Path (Join-Path $target 'onnxruntime_providers_webgpu.dll'))) {
  if (Test-Path $target) { Remove-Item $target -Recurse -Force }
  New-Item $target -ItemType Directory | Out-Null
  Get-Package $runtime $runtimeSha256 @('onnxruntime.dll') 'onnxruntime'
  Get-Package $provider $providerSha256 @('onnxruntime_providers_webgpu.dll') 'webgpu'
}

Write-Host "The cut-out libraries are in $target."
