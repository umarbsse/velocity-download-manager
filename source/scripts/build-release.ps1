<#
.SYNOPSIS
  Builds the release: Rust binaries (static C runtime), Velocity (self-contained
  .NET, ReadyToRun), the browser extension, third-party notices, and the
  Inno Setup installer DownloadManager_Setup_x64.exe with SHA256SUMS.txt, both in the
  installer folder next to source.
.PARAMETER UpdatePublicKey
  Hex Ed25519 public key(s) the build trusts for updates (from `vdm update-keygen`).
  Default: installer\update.pub, the key of the project's own releases.
.PARAMETER UpdateKeyFile
  The private key that belongs to it. When the file exists, update.json (the signed
  update information) is written next to the installer: attach it to the GitHub
  release under exactly that name, or installed copies do not see the release.
  Keep the file secret and backed up: without it no installed copy accepts an update.
.PARAMETER SignCertThumbprint
  Code-signing certificate (in the user's certificate store) used with signtool
  for the executables and the installer. Without it nothing is signed.
.PARAMETER FfmpegPath
  ffmpeg.exe to bundle (an LGPL build; GPL or non-free builds are refused).
  Default: ffmpeg on PATH or in WinGet's links folder.
.NOTES
  yt-dlp comes from third_party\yt-dlp (scripts\get-tools.ps1 fetches the pinned version).
#>
param([string]$UpdatePublicKey = $env:VDM_UPDATE_PUBKEY, [string]$UpdateKeyFile = (Join-Path $env:USERPROFILE '.velocity-release\update.key'), [string]$SignCertThumbprint = '', [string]$FfmpegPath = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\Program Files\dotnet;$env:PATH"
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:DOTNET_NOLOGO = '1'
$out = Join-Path $root 'out'
$stage = Join-Path $out 'stage'
$rustTarget = Join-Path $out 'rust'
$repo = Split-Path -Parent $root
$release = Join-Path $repo 'installer'
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage, $release | Out-Null

function Run([string]$what, [scriptblock]$cmd) {
    Write-Host "=== $what ===" -ForegroundColor Cyan
    $old = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    & $cmd
    $code = $LASTEXITCODE
    $ErrorActionPreference = $old
    if ($code -ne 0) { throw "$what failed (exit $code)" }
}

$version = (Select-String -Path "$root\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
Write-Host "Velocity $version"
if (-not (Select-String -Path "$root\core\crates\vdm-core\res\vdmcore.rc" -SimpleMatch "`"$version`"" -Quiet)) { throw "vdmcore.rc does not say version $version" }

# Rust: static CRT so no Visual C++ runtime is needed; own target folder so the
# different flags do not rebuild the normal release folder.
$env:RUSTFLAGS = '-C target-feature=+crt-static'
if (-not $UpdatePublicKey) { $UpdatePublicKey = (Get-Content "$root\installer\update.pub" -Raw).Trim() }
if ($UpdatePublicKey) { $env:VDM_UPDATE_PUBKEY = $UpdatePublicKey } else { Remove-Item Env:VDM_UPDATE_PUBKEY -ErrorAction SilentlyContinue }
Push-Location $root
try {
    Run 'cargo build (release)' { cargo build --release --target-dir $rustTarget -p vdm-core -p vdm-nmhost -p vdm-cli --bin vdmcore --bin vdm-nmhost --bin vdm }
} finally { Pop-Location; Remove-Item Env:RUSTFLAGS }
foreach ($exe in 'vdmcore.exe', 'vdm-nmhost.exe', 'vdm.exe') { Copy-Item (Join-Path $rustTarget "release\$exe") $stage }

# Velocity: self-contained (no .NET install needed), ReadyToRun for faster start.
# Packages already on this computer are used without asking nuget.org, which is slow or away at times.
$packages = if ($env:NUGET_PACKAGES) { $env:NUGET_PACKAGES } else { "$env:USERPROFILE\.nuget\packages" }
$props = @('-r', 'win-x64', '-p:SelfContained=true', '-p:PublishReadyToRun=true')
Write-Host '=== dotnet restore ===' -ForegroundColor Cyan
$old = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
dotnet restore "$root\ui\Velocity.App" @props --source $packages -v q | Out-Null
$restored = $LASTEXITCODE -eq 0
$ErrorActionPreference = $old
if (-not $restored) { Run 'dotnet restore (nuget.org)' { dotnet restore "$root\ui\Velocity.App" @props -v q } }
Run 'dotnet publish' {
    dotnet publish "$root\ui\Velocity.App" --no-restore -c Release -r win-x64 --self-contained true `
        -p:PublishReadyToRun=true -p:SatelliteResourceLanguages="en%3Bde%3Bes%3Bfr%3Bpt-BR%3Bar%3Bzh-Hans%3Bru%3Bur" `
        -p:DebugType=none -o $stage -v q
}

# Browser extension (Chromium folder to load unpacked; Firefox build for signing).
Push-Location "$root\extension"
try {
    Run 'npm ci' { npm ci --no-fund --no-audit }
    Run 'extension build' { npm run build }
} finally { Pop-Location }
Copy-Item "$root\extension\dist\chromium" "$stage\browser-extension\chromium" -Recurse
Copy-Item "$root\extension\dist\firefox" "$stage\browser-extension\firefox" -Recurse

# Sample downloadable toolbar skin (View > Toolbar > Skin > Install skin...).
& "$PSScriptRoot\make-sample-skin.ps1" -Out "$stage\skins\Badges.vdmskin"
if (-not (Test-Path "$stage\skins\Badges.vdmskin")) { throw 'sample skin not built' }

# yt-dlp (reads video pages) and FFmpeg (merges video and audio): separate
# programs shipped unchanged with their licenses.
$ytdir = Join-Path $root 'third_party\yt-dlp'
$ytVersion = (Get-Content (Join-Path $ytdir 'VERSION') -ErrorAction SilentlyContinue | Select-Object -First 1)
if (-not $ytVersion -or -not (Test-Path "$ytdir\yt-dlp.exe")) { throw 'yt-dlp missing: run scripts\get-tools.ps1' }
$pinned = (Select-String -Path "$PSScriptRoot\get-tools.ps1" -Pattern "Sha256 = '([0-9a-f]{64})'").Matches[0].Groups[1].Value
if ((Get-FileHash "$ytdir\yt-dlp.exe" -Algorithm SHA256).Hash.ToLowerInvariant() -ne $pinned) { throw 'yt-dlp.exe does not match the pinned SHA-256: run scripts\get-tools.ps1' }
Copy-Item "$ytdir\yt-dlp.exe" $stage
Copy-Item "$ytdir\LICENSE" "$stage\yt-dlp-LICENSE.txt"
Copy-Item "$ytdir\THIRD_PARTY_LICENSES.txt" "$stage\yt-dlp-THIRD-PARTY-LICENSES.txt"

# Node.js: yt-dlp runs YouTube's player code with it (all qualities).
$ndir = Join-Path $root 'third_party\nodejs'
$nodeVersion = (Get-Content (Join-Path $ndir 'VERSION') -ErrorAction SilentlyContinue | Select-Object -First 1)
$nodePin = (Select-String -Path "$PSScriptRoot\get-tools.ps1" -Pattern "NodeSha = '([0-9a-f]{64})'").Matches[0].Groups[1].Value
if (-not $nodeVersion -or -not (Test-Path "$ndir\node.exe") -or -not (Test-Path "$ndir\LICENSE")) { throw 'Node.js missing: run scripts\get-tools.ps1' }
if ((Get-FileHash "$ndir\node.exe" -Algorithm SHA256).Hash -ne $nodePin) { throw 'node.exe does not match the pinned SHA-256: run scripts\get-tools.ps1' }
New-Item -ItemType Directory -Force "$stage\nodejs" | Out-Null
Copy-Item "$ndir\node.exe" "$stage\nodejs\node.exe"
Copy-Item "$ndir\LICENSE" "$stage\nodejs\LICENSE.txt"

if (-not $FfmpegPath) { $FfmpegPath = (Get-Command ffmpeg -ErrorAction SilentlyContinue).Source }
if (-not $FfmpegPath) { $FfmpegPath = Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Links\ffmpeg.exe' }
if (-not (Test-Path $FfmpegPath)) { throw 'ffmpeg.exe not found: pass -FfmpegPath (an LGPL build)' }
$ffTarget = @((Get-Item $FfmpegPath).Target) | Where-Object { $_ } | Select-Object -First 1
if ($ffTarget) { $FfmpegPath = $ffTarget }   # WinGet links are symbolic links
$ffInfo = & $FfmpegPath -hide_banner -version
if ($ffInfo -match '--enable-(gpl|nonfree)') { throw "$FfmpegPath is a GPL or non-free build: use an LGPL build" }
$ffVersion = ($ffInfo | Select-Object -First 1) -replace '^ffmpeg version (\S+).*$', '$1'
New-Item -ItemType Directory -Force "$stage\ffmpeg" | Out-Null
Copy-Item $FfmpegPath "$stage\ffmpeg\ffmpeg.exe"
$ffLicense = Get-ChildItem (Split-Path (Split-Path $FfmpegPath)) -Filter 'LICENSE*' -File -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $ffLicense) { throw "FFmpeg license text not found next to $FfmpegPath" }
Copy-Item $ffLicense.FullName "$stage\ffmpeg\LICENSE.txt"
$ffCommit = if ($ffVersion -match '-g([0-9a-f]{7,40})') { $Matches[1] } else { $ffVersion }
@"
FFmpeg $ffVersion (LGPL build by BtbN: https://github.com/BtbN/FFmpeg-Builds), shipped unchanged.
Licensed under the GNU Lesser General Public License; see LICENSE.txt in this folder.
Source code of this version: https://github.com/FFmpeg/FFmpeg/tree/$ffCommit
Build scripts: https://github.com/BtbN/FFmpeg-Builds
Velocity runs ffmpeg.exe as a separate program to merge and convert media.
"@ | Set-Content -Encoding utf8 "$stage\ffmpeg\README.txt"
Write-Host "bundled yt-dlp $ytVersion, Node.js $nodeVersion and FFmpeg $ffVersion"

# Licenses: ours, the .NET runtime's, and every Rust crate compiled in.
Copy-Item "$repo\LICENSE" "$stage\LICENSE.txt"
Copy-Item "$release\README.md" "$stage\README.txt"
$wv = (Select-String -Path "$root\ui\Velocity.App\obj\project.assets.json" -Pattern '"Microsoft\.Web\.WebView2/([0-9.]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$nuget = if ($env:NUGET_PACKAGES) { $env:NUGET_PACKAGES } else { "$env:USERPROFILE\.nuget\packages" }
Copy-Item "$nuget\microsoft.web.webview2\$wv\LICENSE.txt" "$stage\WebView2-LICENSE.txt"
$notices = New-Object System.Text.StringBuilder
[void]$notices.AppendLine("Third-party software in Velocity Download Manager $version")
[void]$notices.AppendLine("=" * 60)
[void]$notices.AppendLine("Velocity.exe includes the .NET $((dotnet --version)) runtime (MIT, see dotnet-LICENSE.txt and dotnet-THIRD-PARTY-NOTICES.txt).")
[void]$notices.AppendLine("Velocity.exe uses the Microsoft Edge WebView2 SDK $wv (see WebView2-LICENSE.txt).")
[void]$notices.AppendLine("yt-dlp.exe is yt-dlp $ytVersion (Unlicense; https://github.com/yt-dlp/yt-dlp), shipped unchanged; the components bundled inside it are listed in yt-dlp-THIRD-PARTY-LICENSES.txt.")
[void]$notices.AppendLine("ffmpeg\ffmpeg.exe is FFmpeg $ffVersion (LGPL), shipped unchanged; see ffmpeg\README.txt and ffmpeg\LICENSE.txt.")
[void]$notices.AppendLine("nodejs\node.exe is Node.js $nodeVersion (MIT and others), shipped unchanged; see nodejs\LICENSE.txt.")
[void]$notices.AppendLine("vdmcore.exe, vdm-nmhost.exe and vdm.exe include the following Rust crates and C libraries")
[void]$notices.AppendLine("(libcurl, SQLite, nghttp2 and zlib are compiled in through their -sys crates).")
[void]$notices.AppendLine('')
$meta = (cargo metadata --format-version 1 --manifest-path "$root\Cargo.toml" | ConvertFrom-Json)
$byId = @{}; foreach ($p in $meta.packages) { $byId["$($p.name) $($p.version)"] = $p }
$used = cargo tree --manifest-path "$root\Cargo.toml" -e normal --prefix none --format '{p}' -p vdm-core -p vdm-nmhost -p vdm-cli |
    ForEach-Object { ($_ -replace ' \(.*\)$', '' -replace '^(\S+) v', '$1 ').Trim() } | Sort-Object -Unique
foreach ($u in $used) {
    $p = $byId[$u]
    if (-not $p -or $p.source -eq $null) { continue }   # our own crates
    [void]$notices.AppendLine("-" * 60)
    [void]$notices.AppendLine("$($p.name) $($p.version) - $($p.license)")
    if ($p.repository) { [void]$notices.AppendLine($p.repository) }
    $dir = Split-Path $p.manifest_path
    foreach ($f in Get-ChildItem $dir -File | Where-Object { $_.Name -match '^(LICEN[CS]E|COPYING|NOTICE)' }) {
        [void]$notices.AppendLine('')
        [void]$notices.AppendLine("[$($f.Name)]")
        [void]$notices.AppendLine((Get-Content $f.FullName -Raw))
    }
}
[IO.File]::WriteAllText("$stage\THIRD-PARTY-NOTICES.txt", $notices.ToString())
$dotnetRoot = Split-Path (Get-Command dotnet).Source
Copy-Item "$dotnetRoot\LICENSE.txt" "$stage\dotnet-LICENSE.txt"
Copy-Item "$dotnetRoot\ThirdPartyNotices.txt" "$stage\dotnet-THIRD-PARTY-NOTICES.txt"

# The executables must not need the Visual C++ runtime.
$dumpbin = Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft Visual Studio" -Recurse -Filter dumpbin.exe -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match 'Hostx64\\x64' } | Select-Object -First 1
if ($dumpbin) {
    foreach ($exe in 'vdmcore.exe', 'vdm-nmhost.exe', 'vdm.exe') {
        $deps = & $dumpbin.FullName /nologo /dependents "$stage\$exe" | Select-String '\.dll' | ForEach-Object { $_.Line.Trim() }
        if ($deps | Where-Object { $_ -match '(?i)^(vcruntime|msvcp|ucrtbase)|api-ms-win-crt' }) { throw "$exe needs the C runtime: $($deps -join ', ')" }
        Write-Host "$exe depends on: $($deps -join ', ')"
    }
} else { Write-Host 'dumpbin not found: C runtime dependency not checked' -ForegroundColor Yellow }

function Sign($files) {
    if (-not $SignCertThumbprint) { return }
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter signtool.exe | Where-Object { $_.FullName -match '\\x64\\' } | Select-Object -Last 1
    Run 'signtool' { & $signtool.FullName sign /sha1 $SignCertThumbprint /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 $files }
}
Sign (@('Velocity.exe', 'vdmcore.exe', 'vdm-nmhost.exe', 'vdm.exe') | ForEach-Object { Join-Path $stage $_ })

# Installer.
$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 (ISCC.exe) not found' }
Run 'Inno Setup' { & $iscc /Q "/DAppVersion=$version" "/DStage=$stage" "/DOutDir=$release" "$root\installer\velocity.iss" }
$setup = Join-Path $release 'DownloadManager_Setup_x64.exe'
Sign @($setup)
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLowerInvariant()
New-Item -ItemType Directory -Force "$release\skins" | Out-Null
Copy-Item "$stage\skins\Badges.vdmskin" "$release\skins\Badges.vdmskin" -Force
"$hash  DownloadManager_Setup_x64.exe" | Set-Content -Encoding ascii (Join-Path $release 'SHA256SUMS.txt')
Write-Host ("Built {0} ({1:N1} MB), SHA-256 {2}" -f $setup, ((Get-Item $setup).Length / 1MB), $hash) -ForegroundColor Green
# Signed update information: what installed copies read from the latest release.
$updateJson = Join-Path $release 'update.json'
Remove-Item $updateJson -ErrorAction SilentlyContinue
if (Test-Path $UpdateKeyFile) {
    $log = [IO.File]::ReadAllText("$root\CHANGELOG.md")
    $m = [regex]::Match($log, "(?ms)^## \[$([regex]::Escape($version))\][^\n]*\n(.*?)(?=^## \[|\z)")
    if (-not $m.Success) { throw "CHANGELOG.md has no section for $version" }
    $notesFile = Join-Path $out 'release-notes.txt'
    [IO.File]::WriteAllText($notesFile, $m.Groups[1].Value.Trim())
    $page = 'https://github.com/umarbsse/velocity-download-manager/releases'
    Run 'update-sign' { & "$stage\vdm.exe" update-sign --key $UpdateKeyFile --installer $setup --url "$page/download/v$version/DownloadManager_Setup_x64.exe" --version $version --notes $notesFile --notes-url "$page/tag/v$version" --valid-days 730 --out $updateJson }
    Write-Host "Signed update information: $updateJson" -ForegroundColor Green
} else { Write-Host "Note: no private update key ($UpdateKeyFile): update.json not written, installed copies will not be offered this version." -ForegroundColor Yellow }
if (-not $SignCertThumbprint) { Write-Host 'Note: not code-signed (Windows SmartScreen will warn when it is first run).' -ForegroundColor Yellow }
