<#
.SYNOPSIS
  Fetches yt-dlp (pinned version, SHA-256 checked) and its license texts into
  third_party\yt-dlp, and Node.js (runs YouTube's player code for yt-dlp) with
  its license into third_party\nodejs, for the release build. Contacts
  github.com, raw.githubusercontent.com and nodejs.org only.
.NOTES
  To move to a newer yt-dlp: set $Version and $Sha256 from the release's
  SHA2-256SUMS, run this script, then run the tests and scripts\e2e-browser.ps1 -Site.
#>
param(
    [string]$Version = '2026.12.12',
    [string]$Sha256 = '4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6',
    [string]$NodeVersion = '26.5.0',
    [string]$NodeSha = '119d6fa70e6ae1b15b90688ab6bcc8e3a2819acea021af196895cab1843645af'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dir = Join-Path $root 'third_party\yt-dlp'
New-Item -ItemType Directory -Force $dir | Out-Null
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$exe = Join-Path $dir 'yt-dlp.exe'
$have = if (Test-Path $exe) { (Get-FileHash $exe -Algorithm SHA256).Hash.ToLowerInvariant() } else { '' }
if ($have -ne $Sha256) {
    $tmp = "$exe.download"
    Invoke-WebRequest "https://github.com/yt-dlp/yt-dlp/releases/download/$Version/yt-dlp.exe" -OutFile $tmp -UseBasicParsing
    $got = (Get-FileHash $tmp -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($got -ne $Sha256) { Remove-Item $tmp; throw "yt-dlp.exe SHA-256 mismatch: expected $Sha256, got $got" }
    Move-Item $tmp $exe -Force
}
foreach ($f in 'LICENSE', 'THIRD_PARTY_LICENSES.txt') {
    Invoke-WebRequest "https://raw.githubusercontent.com/yt-dlp/yt-dlp/$Version/$f" -OutFile (Join-Path $dir $f) -UseBasicParsing
}
Set-Content -Encoding ascii (Join-Path $dir 'VERSION') $Version
Write-Host "yt-dlp $Version ready in $dir"

# Node.js: an installed copy of the same version is used when its checksum matches.
$ndir = Join-Path $root 'third_party\nodejs'
New-Item -ItemType Directory -Force $ndir | Out-Null
$node = Join-Path $ndir 'node.exe'
function Test-Node($f) { (Test-Path $f) -and (Get-FileHash $f -Algorithm SHA256).Hash -eq $NodeSha }
if (-not (Test-Node $node)) {
    $installed = Join-Path $env:ProgramFiles 'nodejs\node.exe'
    if (Test-Node $installed) { Copy-Item $installed $node -Force }
    else {
        Invoke-WebRequest "https://nodejs.org/dist/v$NodeVersion/win-x64/node.exe" -OutFile "$node.download" -UseBasicParsing
        if (-not (Test-Node "$node.download")) { Remove-Item "$node.download"; throw 'node.exe SHA-256 mismatch' }
        Move-Item "$node.download" $node -Force
    }
}
if (-not (Test-Path "$ndir\LICENSE")) {
    Invoke-WebRequest "https://raw.githubusercontent.com/nodejs/node/v$NodeVersion/LICENSE" -OutFile "$ndir\LICENSE" -UseBasicParsing
}
Set-Content -Encoding ascii (Join-Path $ndir 'VERSION') $NodeVersion
Write-Host "Node.js $NodeVersion ready in $ndir"
