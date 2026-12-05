# SPDX-License-Identifier: AGPL-3.0-or-later
# Make the release zips of fast: build both variants, sign fastw.exe and
# SHA256SUMS with the release key, pack.
#
#   powershell -File tools\release.ps1 -Key PATH\fast-release-signing.key
#
# Writes dist\fast-win32-x64.zip and dist\fast-win32-x64-secure.zip (fast Pro:
# fast-pro-win32-x64*.zip). The key stays outside every repository; make
# one with: cargo run -p fast-sign --features tool -- keypair FILE, and put
# the printed public key into RELEASE_KEYS (crates/fast-sign/src/lib.rs)
# before building.
param(
    [Parameter(Mandatory = $true)] [string] $Key,
    [string] $Toolchain = ""
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$name = if (Test-Path "crates\fast-pro") { "fast-pro" } else { "fast" }
[string[]] $cargo = if ($Toolchain) { @("+$Toolchain") } else { @() }

& cargo @cargo build -q --release -p fast-sign --features tool
if ($LASTEXITCODE) { throw "fast-sign did not build" }
$sign = Join-Path $root "target\release\fast-sign.exe"
$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force $dist | Out-Null

foreach ($variant in @("", "secure")) {
    [string[]] $features = if ($variant) { @("--features", "fast/secure,fast-cli/secure") } else { @() }
    $target = Join-Path $root "target\release-$(if ($variant) { $variant } else { 'plain' })"
    & cargo @cargo build -q --release --target-dir $target @features
    if ($LASTEXITCODE) { throw "the $variant build failed" }
    $zipName = "$name-win32-x64$(if ($variant) { "-$variant" })"
    $dir = Join-Path $dist $zipName
    Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
    New-Item -ItemType Directory $dir | Out-Null
    Copy-Item "$target\release\fastw.exe", "$target\release\fast.exe" $dir
    Copy-Item README.md, LICENSE $dir
    & $sign sign $Key "$dir\fastw.exe"
    if ($LASTEXITCODE) { throw "signing fastw.exe failed" }
    & $sign sums $Key $dir | Out-Null
    if ($LASTEXITCODE) { throw "SHA256SUMS failed" }
    & "$dir\fast.exe" verify $dir
    if ($LASTEXITCODE) { throw "$zipName does not verify: is its public key in RELEASE_KEYS?" }
    $zip = "$dir.zip"
    Remove-Item $zip -ErrorAction SilentlyContinue
    Compress-Archive -Path "$dir\*" -DestinationPath $zip
    "made $zip"
}
