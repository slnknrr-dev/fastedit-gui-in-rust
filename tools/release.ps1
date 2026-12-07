# SPDX-License-Identifier: AGPL-3.0-or-later
# Make the release zips of fast: build both variants, sign fastw.exe and
# SHA256SUMS with the release key, pack.
#
#   powershell -File tools\release.ps1 -Key PATH\fast-release-signing.key
#   pwsh -File tools/release.ps1 -Signer https://slnknrr.xyz/api/licensing -Audience https://slnknrr.xyz
#
# -Key signs here with a key file. -Signer asks a signing service that holds
# the key: only hashes are sent (fast-sign digest / sums-digest), and the
# signatures that come back are checked against the key before they are
# attached. In GitHub Actions the bearer is a fresh OIDC token of the job for
# -Audience (it lives minutes, so one is taken for every call); elsewhere -Token.
#
# Writes dist\fast-win32-x64.zip and dist\fast-win32-x64-secure.zip (fast Pro:
# fast-pro-win32-x64*.zip). Put the public release key into RELEASE_KEYS
# (crates/fast-sign/src/lib.rs) before building, or the zips do not verify.
param(
    [string] $Key = "",
    [string] $Signer = "",
    [string] $Token = "",
    [string] $Audience = "",
    [string] $Toolchain = ""
)
$ErrorActionPreference = "Stop"
if (-not $Key -and -not ($Signer -and ($Token -or $Audience))) { throw "either -Key FILE, or -Signer URL with -Audience (GitHub Actions) or -Token" }
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$pro = Test-Path "crates\fast-pro"
$name = if ($pro) { "fast-pro" } else { "fast" }
[string[]] $cargo = if ($Toolchain) { @("+$Toolchain") } else { @() }

& cargo @cargo build -q --release -p fast-sign --features tool
if ($LASTEXITCODE) { throw "fast-sign did not build" }
$sign = Join-Path $root "target\release\fast-sign.exe"
$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force $dist | Out-Null

function Get-Bearer {
    if ($Token) { return $Token }
    $r = Invoke-RestMethod -Uri "$env:ACTIONS_ID_TOKEN_REQUEST_URL&audience=$Audience" -Headers @{ Authorization = "bearer $env:ACTIONS_ID_TOKEN_REQUEST_TOKEN" }
    $r.value
}

# One signature from the service: Ed25519 over context ‖ 0 ‖ hash.
function Get-Signature([string] $context, [string] $hash) {
    $body = @{ items = @(@{ context = $context; sha256 = $hash }) } | ConvertTo-Json -Depth 4
    $r = Invoke-RestMethod -Method Post -Uri "$Signer/release/sign" -ContentType "application/json" `
        -Headers @{ Authorization = "Bearer $(Get-Bearer)" } -Body $body
    @{ key = $r.key; sig = $r.signatures[0] }
}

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
    # fast Pro ships its own README (the one GitHub shows for the repository)
    $readme = if ($pro -and (Test-Path ".github\README.md")) { ".github\README.md" } else { "README.md" }
    Copy-Item $readme (Join-Path $dir "README.md")
    Copy-Item LICENSE $dir
    if ($Key) {
        & $sign sign $Key "$dir\fastw.exe"
        if ($LASTEXITCODE) { throw "signing fastw.exe failed" }
        & $sign sums $Key $dir | Out-Null
        if ($LASTEXITCODE) { throw "SHA256SUMS failed" }
    } else {
        $h = (& $sign digest "$dir\fastw.exe").Trim()
        if ($LASTEXITCODE) { throw "fast-sign digest failed" }
        $s = Get-Signature "fast-release-1" $h
        & $sign attach "$dir\fastw.exe" $s.key $s.sig
        if ($LASTEXITCODE) { throw "the service's signature of fastw.exe does not check" }
        $h = (& $sign sums-digest $dir).Trim()
        if ($LASTEXITCODE) { throw "SHA256SUMS failed" }
        $s = Get-Signature "fast-sums-1" $h
        & $sign sums-attach $dir $s.key $s.sig
        if ($LASTEXITCODE) { throw "the service's signature of SHA256SUMS does not check" }
    }
    & "$dir\fast.exe" verify $dir
    if ($LASTEXITCODE) { throw "$zipName does not verify: is its public key in RELEASE_KEYS?" }
    $zip = "$dir.zip"
    Remove-Item $zip -ErrorAction SilentlyContinue
    Compress-Archive -Path "$dir\*" -DestinationPath $zip
    "made $zip"
}
