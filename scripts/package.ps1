# Makes the release zip from a release build: dist\SC-MFD-<version>-win64.zip and its .sha256.
# The same script runs on your PC and in GitHub Actions (.github/workflows/release.yml).
#
#   cargo build --release --locked
#   pwsh scripts\package.ps1
param(
    # defaults to the version in Cargo.toml
    [string]$Version = "",
    [string]$Exe = "target\release\SC-MFD.exe"
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $Version) {
    $line = Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $line) { throw "no version in Cargo.toml" }
    $Version = $line.Matches[0].Groups[1].Value
}
if (-not (Test-Path $Exe)) { throw "$Exe not found: run cargo build --release first" }

$name = "SC-MFD-$Version-win64"
$stage = Join-Path ([System.IO.Path]::GetTempPath()) "$name-$PID"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null

Copy-Item $Exe (Join-Path $stage "SC-MFD.exe")
foreach ($f in "LICENSE", "README.md", "THIRD-PARTY-NOTICES.md") { Copy-Item $f $stage }
Copy-Item -Recurse docs (Join-Path $stage "docs")

New-Item -ItemType Directory -Force dist | Out-Null
$zip = Join-Path $root "dist\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
Remove-Item -Recurse -Force $stage

$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
"$hash  $name.zip" | Set-Content -NoNewline -Encoding ascii "$zip.sha256"
Write-Host "made $zip"
Write-Host "sha256 $hash"
