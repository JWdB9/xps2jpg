# Builds xps2jpg.exe. Every build raises the patch number (1.0.1 -> 1.0.2) in Cargo.toml,
# and that number is what the program shows in the bottom-right corner.
# Usage:  .\build.ps1
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$toml = [IO.File]::ReadAllText("$PSScriptRoot\Cargo.toml")
$rx = [regex]'(?m)^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"'
$m = $rx.Match($toml)
if (-not $m.Success) { throw 'No version line found in Cargo.toml' }
$old = "$($m.Groups[1].Value).$($m.Groups[2].Value).$($m.Groups[3].Value)"
$new = "$($m.Groups[1].Value).$($m.Groups[2].Value).$([int]$m.Groups[3].Value + 1)"
$toml = $rx.Replace($toml, "version = `"$new`"", 1)
[IO.File]::WriteAllText("$PSScriptRoot\Cargo.toml", $toml, (New-Object Text.UTF8Encoding $false))
Write-Host "Version $old -> $new"

& "$PSScriptRoot\assets\make_icon.ps1"
cargo build --release
if ($LASTEXITCODE -ne 0) {
    # Put the old number back so a failed build doesn't use up a version.
    [IO.File]::WriteAllText("$PSScriptRoot\Cargo.toml", $rx.Replace($toml, "version = `"$old`"", 1), (New-Object Text.UTF8Encoding $false))
    throw "Build failed; version stays $old"
}

New-Item -ItemType Directory -Force "$PSScriptRoot\dist" | Out-Null
Copy-Item "$PSScriptRoot\target\release\xps2jpg.exe" "$PSScriptRoot\dist\xps2jpg.exe" -Force
Write-Host "Built dist\xps2jpg.exe  v$new"

# Distribution zip in release\
& "$PSScriptRoot\package.ps1"
