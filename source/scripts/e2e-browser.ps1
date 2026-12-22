<#
.SYNOPSIS
  Real-browser end-to-end test: Edge with the unpacked extension downloads a file
  from vdm-testserver; the extension hands it to vdm-nmhost, which hands it to an
  isolated vdmcore. Checks that Velocity completed the file and the browser kept
  no copy.
  With -Media: a page loads an HLS stream; the extension's "Download this video"
  panel is clicked with real input events (DevTools protocol) and Velocity must
  download the stream.
.NOTES
  - Registers the native host under HKCU for the test and unregisters it at the end.
  - Uses a throwaway Edge profile, its own data/download folders and pipe name.
  - Requires: cargo build --workspace; (cd extension; npm run build).
#>
param(
    [string]$Browser = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe",
    [string]$Work = (Join-Path $env:TEMP 'vdm-browser-e2e'),
    [int]$Port = 8791,
    [switch]$Confirm,  # test the confirm-dialog path (download parked for the UI)
    [switch]$Media,    # test stream detection and the in-page download panel
    [string]$Lang = '',  # browser UI language (e.g. de): the extension follows it
    [string]$PanelButton = '*Download this video*',  # the panel button text in that language
    [int]$DebugPort = 9333,
    [switch]$Fast,     # a small file at full speed (finishes before a slow hand-off could cancel it)
    [switch]$SlowHost, # the native host starts ~2 s late, like a cold start on a slow PC
    [string]$Site = '', # a real video page (e.g. a YouTube address): panel -> quality -> yt-dlp -> merged file
    [string]$Ytdlp = ''  # yt-dlp.exe for -Site (default: third_party\yt-dlp\yt-dlp.exe)
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $root 'target\debug'
$ext = Join-Path $root 'extension\dist\chromium'
foreach ($f in "$bin\vdmcore.exe", "$bin\vdm-nmhost.exe", "$bin\vdm-testserver.exe", "$ext\manifest.json", $Browser) {
    if (-not (Test-Path $f)) { throw "missing $f" }
}

Get-Process msedge -ErrorAction SilentlyContinue | Out-Null
Remove-Item $Work -Recurse -Force -ErrorAction SilentlyContinue
$data = Join-Path $Work 'data'; $out = Join-Path $Work 'velocity'; $profile = Join-Path $Work 'profile'; $browserDl = Join-Path $Work 'browser-downloads'
New-Item -ItemType Directory -Force $data, $out, "$profile\Default", $browserDl | Out-Null
$pipeName = 'vdm-e2e-' + [guid]::NewGuid().ToString('N')

$env:VDM_DATA_DIR = $data; $env:VDM_PIPE_NAME = $pipeName; $env:VDM_NO_TRAY = '1'; $env:VDM_CORE_PATH = "$bin\vdmcore.exe"
$wrapper = Join-Path $Work 'nmhost.bat'
@"
@echo off
set VDM_DATA_DIR=$data
set VDM_PIPE_NAME=$pipeName
set VDM_NO_TRAY=1
set VDM_CORE_PATH=$bin\vdmcore.exe
$(if ($SlowHost) { 'ping -n 3 127.0.0.1 >nul' })
"$bin\vdm-nmhost.exe" %*
"@ | Set-Content -Encoding ascii $wrapper

# --- minimal pipe client ---------------------------------------------------
Add-Type -AssemblyName System.Core
function Connect-Core {
    for ($i = 0; $i -lt 100; $i++) {
        try {
            $p = New-Object System.IO.Pipes.NamedPipeClientStream('.', $pipeName, [System.IO.Pipes.PipeDirection]::InOut)
            $p.Connect(200)
            $script:core = $p; $script:nextId = 1
            $token = (Get-Content (Join-Path $data 'ipc.token') -Raw).Trim()
            $r = Invoke-Core @{ type = 'hello'; token = $token; client = 'e2e'; protocol = 1 }
            if ($r.ok) { return }
        } catch { Start-Sleep -Milliseconds 150 }
    }
    throw 'cannot connect to vdmcore'
}
function Invoke-Core([hashtable]$req) {
    $req.id = $script:nextId++
    $bytes = [Text.Encoding]::UTF8.GetBytes(($req | ConvertTo-Json -Depth 10 -Compress))
    $script:core.Write([BitConverter]::GetBytes([int]$bytes.Length), 0, 4)
    $script:core.Write($bytes, 0, $bytes.Length); $script:core.Flush()
    while ($true) {
        $hdr = New-Object byte[] 4; $n = 0
        while ($n -lt 4) { $n += $script:core.Read($hdr, $n, 4 - $n) }
        $len = [BitConverter]::ToInt32($hdr, 0); $buf = New-Object byte[] $len; $n = 0
        while ($n -lt $len) { $n += $script:core.Read($buf, $n, $len - $n) }
        $msg = [Text.Encoding]::UTF8.GetString($buf) | ConvertFrom-Json
        if ($msg.type -eq 'response' -and $msg.id -eq $req.id) { return $msg }
    }
}

# --- minimal DevTools protocol client (only for -Media) -----------------------
function Open-Cdp([string]$urlLike) {
    $deadline = (Get-Date).AddSeconds(20)
    while ((Get-Date) -lt $deadline) {
        try {
            # Windows PowerShell passes a JSON array down the pipeline as one object: unroll it.
            $list = Invoke-RestMethod "http://127.0.0.1:$DebugPort/json"
            $t = @($list | ForEach-Object { $_ }) | Where-Object { $_.type -eq 'page' -and $_.url -like $urlLike } | Select-Object -First 1
            $script:cdpTargets = @($list | ForEach-Object { "$($_.type) $($_.url)" }) -join '; '
            if ($t) {
                $ws = New-Object System.Net.WebSockets.ClientWebSocket
                $ws.ConnectAsync([Uri]$t.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait()
                $script:cdp = $ws; $script:cdpId = 0
                return
            }
        } catch { $script:cdpErr = "$_" }
        Start-Sleep -Milliseconds 500
    }
    throw "no browser tab like $urlLike (targets: $script:cdpTargets; last error: $script:cdpErr)"
}
function Invoke-Cdp([string]$method, [hashtable]$params = @{}) {
    $id = ++$script:cdpId
    $bytes = [Text.Encoding]::UTF8.GetBytes((@{ id = $id; method = $method; params = $params } | ConvertTo-Json -Depth 10 -Compress))
    $null = $script:cdp.SendAsync((New-Object 'ArraySegment[byte]' -ArgumentList @(, $bytes)), 'Text', $true, [Threading.CancellationToken]::None).Wait()
    while ($true) {
        $ms = New-Object IO.MemoryStream
        do {
            $buf = New-Object byte[] 65536
            $r = $script:cdp.ReceiveAsync((New-Object 'ArraySegment[byte]' -ArgumentList @(, $buf)), [Threading.CancellationToken]::None).Result
            $ms.Write($buf, 0, $r.Count)
        } until ($r.EndOfMessage)
        $msg = [Text.Encoding]::UTF8.GetString($ms.ToArray()) | ConvertFrom-Json
        if ($msg.id -eq $id) {
            if ($msg.error) { throw "CDP $method failed: $($msg.error.message)" }
            return $msg.result
        }
    }
}
function Get-NodeText($node) {
    $t = if ($node.nodeType -eq 3) { $node.nodeValue } else { '' }
    foreach ($c in @($node.children)) { if ($c) { $t += Get-NodeText $c } }
    return $t
}
# First <button> whose text matches, searching into (closed) shadow roots.
function Find-Button($node, [string]$like) {
    if ($node.nodeName -eq 'BUTTON' -and (Get-NodeText $node) -like $like) { return $node }
    foreach ($c in @($node.children) + @($node.shadowRoots)) {
        if ($c) { $f = Find-Button $c $like; if ($f) { return $f } }
    }
    return $null
}
function Click-Button([string]$like, [int]$timeout = 20) {
    $deadline = (Get-Date).AddSeconds($timeout)
    while ((Get-Date) -lt $deadline) {
        try {
            # Search only Velocity's panel (busy pages such as YouTube have huge, changing documents).
            $doc = Invoke-Cdp 'DOM.getDocument' @{ depth = 1 }
            $panelNode = (Invoke-Cdp 'DOM.querySelector' @{ nodeId = $doc.root.nodeId; selector = 'velocity-dm-panel' }).nodeId
            $b = $null
            if ($panelNode) {
                $tree = (Invoke-Cdp 'DOM.describeNode' @{ nodeId = $panelNode; depth = -1; pierce = $true }).node
                $b = Find-Button $tree $like
            }
            if ($b) {
                $q = (Invoke-Cdp 'DOM.getBoxModel' @{ backendNodeId = $b.backendNodeId }).model.content
                $x = ($q[0] + $q[2] + $q[4] + $q[6]) / 4; $y = ($q[1] + $q[3] + $q[5] + $q[7]) / 4
                foreach ($type in 'mouseMoved', 'mousePressed', 'mouseReleased') {
                    $null = Invoke-Cdp 'Input.dispatchMouseEvent' @{ type = $type; x = $x; y = $y; button = 'left'; clickCount = 1 }
                }
                "clicked '$((Get-NodeText $b).Trim())' at $([int]$x),$([int]$y)"
                return
            }
        } catch { $script:clickErr = "$_" }   # the node went away while the page changed: look again
        Start-Sleep -Milliseconds 500
    }
    throw "FAILED: no button like '$like' appeared on the page (last error: $script:clickErr)"
}

$srv = $null; $coreProc = $null; $edge = $null
try {
    $srv = Start-Process "$bin\vdm-testserver.exe" -ArgumentList "--addr 127.0.0.1:$Port" -PassThru -WindowStyle Hidden
    $coreProc = Start-Process "$bin\vdmcore.exe" -PassThru -WindowStyle Hidden
    Connect-Core

    # Downloads go to the test folder; start without the confirm dialog unless -Confirm.
    $s = (Invoke-Core @{ type = 'get_settings' }).result
    $s.default_dir = $out
    foreach ($c in $s.categories) { $c.folder = Join-Path $out $c.name }
    $s.browser.confirm_dialog = [bool]$Confirm
    $s.media.container = 'ts'   # a single TS track needs no FFmpeg
    if ($Site) {
        $s.media.container = 'mp4'
        $s.media.ytdlp_path = if ($Ytdlp) { $Ytdlp } else { Join-Path $root 'third_party\yt-dlp\yt-dlp.exe' }
        # FFmpeg merges the video and audio tracks: from PATH, or WinGet's links folder.
        $ff = (Get-Command ffmpeg -ErrorAction SilentlyContinue).Source
        if (-not $ff) { $ff = Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Links\ffmpeg.exe' }
        if (-not (Test-Path $ff)) { throw 'FFmpeg is needed for -Site (merging video and audio)' }
        $s.media.ffmpeg_path = (Get-Item $ff).FullName
        $script:ffprobe = Join-Path (Split-Path $ff) 'ffprobe.exe'
    }
    $null = Invoke-Core @{ type = 'set_settings'; settings = $s }

    $reg = & "$bin\vdm-nmhost.exe" --register --host-path $wrapper
    "native host: $($reg -join '; ')"

    # Throwaway profile: no prompt, browser downloads (if any) go to a test folder.
    @{ download = @{ default_directory = $browserDl; prompt_for_download = $false; directory_upgrade = $true };
       browser = @{ has_seen_welcome_page = $true } } | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 "$profile\Default\Preferences"

    $size = if ($Fast) { 40000 } else { 3000000 }
    $url = if ($Site) { $Site } elseif ($Media) { "http://127.0.0.1:$Port/hls/page" } else { if ($Fast) { "http://127.0.0.1:$Port/file/${size}?seed=71&name=browser-test.zip" } else { "http://127.0.0.1:$Port/file/${size}?seed=71&rate=1000000&name=browser-test.zip" } }
    [string[]]$debugArg = @(); if ($Media -or $Site) { $debugArg += "--remote-debugging-port=$DebugPort" }
    # The browser's display language comes from the profile ("--lang" makes Edge restart).
    if ($Lang) { @{ intl = @{ app_locale = $Lang } } | ConvertTo-Json | Set-Content -Encoding utf8 "$profile\Local State" }
    $edgeArgs = $debugArg + @("--user-data-dir=`"$profile`"", "--load-extension=`"$ext`"", '--no-first-run', '--no-default-browser-check',
                  '--disable-features=DisableLoadExtensionCommandLineSwitch', '--disable-sync', "about:blank")
    $edge = Start-Process $Browser -ArgumentList $edgeArgs -PassThru
    Start-Sleep -Seconds 6   # let the extension's service worker start
    Start-Process $Browser -ArgumentList @("--user-data-dir=`"$profile`"", $url) | Out-Null

    if ($Site) {
        Open-Cdp "$Site*"
        Click-Button $PanelButton 60
        Click-Button '*0p*' 120   # first quality (240p, 360p, 1080p, ...)
        $deadline = (Get-Date).AddSeconds(240); $done = $null; $failed = $null
        while ((Get-Date) -lt $deadline -and -not $done -and -not $failed) {
            Start-Sleep -Seconds 1
            $list = (Invoke-Core @{ type = 'list' }).result
            $done = $list | Where-Object { $_.status -eq 'completed' -and $_.media }
            $failed = $list | Where-Object { $_.status -eq 'failed' }
        }
        if (-not $done) { throw "FAILED: Velocity did not complete the site video. Downloads: $(((Invoke-Core @{ type = 'list' }).result | ConvertTo-Json -Compress))" }
        $file = Get-Item $done.final_path
        "Velocity completed the site video: $($file.FullName) ($($file.Length) bytes)"
        $probe = $script:ffprobe
        if ($probe -and (Test-Path $probe)) {
            $streams = & $probe -v error -show_entries stream=codec_type -of csv=p=0 $file.FullName
            "streams: $($streams -join ', ')"
            if (-not (($streams -contains 'video') -and ($streams -contains 'audio'))) { throw "FAILED: expected video and audio in $($file.Name)" }
        }
        'PASS: the page''s video was offered in the panel, read with yt-dlp, downloaded and merged.'
        return
    }
    if ($Media) {
        Open-Cdp '*hls/page*'
        Click-Button $PanelButton 30
        Click-Button '*Default*' 20
        $deadline = (Get-Date).AddSeconds(45); $done = $null
        while ((Get-Date) -lt $deadline -and -not $done) {
            Start-Sleep -Seconds 1
            $done = (Invoke-Core @{ type = 'list' }).result | Where-Object { $_.status -eq 'completed' -and $_.media }
        }
        if (-not $done) { throw "FAILED: Velocity did not complete the stream. Downloads: $(((Invoke-Core @{ type = 'list' }).result | ConvertTo-Json -Compress))" }
        $file = Get-Item $done.final_path
        if ($file.Length -ne 300000) { throw "FAILED: stream file has $($file.Length) bytes, expected 300000" }
        "Velocity completed the stream: $($done.final_path) ($($file.Length) bytes, named after the page title)"
        'PASS: the page''s stream was detected and downloaded from the in-page panel.'
        return
    }

    $deadline = (Get-Date).AddSeconds(45); $done = $null; $pending = $null
    while ((Get-Date) -lt $deadline -and -not $done) {
        Start-Sleep -Seconds 1
        if ($Confirm) {
            $p = (Invoke-Core @{ type = 'take_pending_adds' }).result
            if ($p) { $pending = $p; break }
        }
        $done = (Invoke-Core @{ type = 'list' }).result | Where-Object { $_.status -eq 'completed' -and $_.file_name -eq 'browser-test.zip' }
    }
    Start-Sleep -Seconds 2   # a browser copy that slipped through has finished by now
    $browserCopies = Get-ChildItem $browserDl -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -like 'browser-test*' }
    if ($Confirm) {
        if (-not $pending) { throw 'FAILED: no download was handed over for confirmation' }
        "handed over for confirmation: $($pending[0].add.url) (referer: $($pending[0].add.referer))"
    } else {
        if (-not $done) { throw "FAILED: Velocity did not complete the download. Downloads in Velocity: $(((Invoke-Core @{ type = 'list' }).result | ConvertTo-Json -Compress))" }
        $file = Get-Item $done.final_path
        if ($file.Length -ne $size) { throw "FAILED: wrong size $($file.Length)" }
        "Velocity completed: $($done.final_path) ($($file.Length) bytes)"
    }
    if ($browserCopies) { throw "FAILED: the browser also saved the file: $($browserCopies.Name -join ', ')" }
    'PASS: browser download was caught and handed to Velocity; the browser kept no copy.'
}
finally {
    Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" | Where-Object { $_.CommandLine -like "*$profile*" } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    try { if ($script:core) { $null = Invoke-Core @{ type = 'shutdown' } } } catch {}
    Start-Sleep -Milliseconds 500
    if ($coreProc -and -not $coreProc.HasExited) { Stop-Process -Id $coreProc.Id -Force -ErrorAction SilentlyContinue }
    & "$bin\vdm-nmhost.exe" --unregister | Out-Null
    if ($srv) { Stop-Process -Id $srv.Id -ErrorAction SilentlyContinue }
    "cleanup done (native host unregistered)"
}
