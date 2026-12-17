# Makes the distribution zip: release\XPS2JPG_v<version>.zip with xps2jpg.exe and README.txt.
# build.ps1 runs this after every build; it can also be run on its own for the current dist\xps2jpg.exe.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$m = [regex]::Match([IO.File]::ReadAllText("$PSScriptRoot\Cargo.toml"), '(?m)^version\s*=\s*"([^"]+)"')
$ver = $m.Groups[1].Value
$exe = "$PSScriptRoot\dist\xps2jpg.exe"
if (-not (Test-Path $exe)) { throw 'dist\xps2jpg.exe not found; run build.ps1 first' }

$stage = Join-Path ([IO.Path]::GetTempPath()) "xps2jpg_pkg_$ver"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force "$stage\XPS2JPG" | Out-Null
Copy-Item $exe "$stage\XPS2JPG\xps2jpg.exe"
Copy-Item "$PSScriptRoot\assets\README.txt" "$stage\XPS2JPG\README.txt"

New-Item -ItemType Directory -Force "$PSScriptRoot\release" | Out-Null
$zip = "$PSScriptRoot\release\XPS2JPG_v$ver.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path "$stage\XPS2JPG" -DestinationPath $zip -CompressionLevel Optimal
Remove-Item -Recurse -Force $stage
Write-Host "Package: release\XPS2JPG_v$ver.zip"
