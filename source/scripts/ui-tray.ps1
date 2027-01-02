<#
.SYNOPSIS
  Downloads from the browser while Velocity's main window is closed, and the
  tray: the question and the download window come alone, the main window stays
  away, the green arrow icon lists hidden downloads and those of a queue, and
  Velocity ends after the last one. Drives the real UI in an isolated copy.
.NOTES
  Requires debug builds and a connected, unlocked desktop. About a minute.
#>
param([string]$Out = (Join-Path $env:TEMP 'vdm-ui-tray'), [int]$Port = 8783)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force "$Out\data" | Out-Null
$env:VDM_DATA_DIR = "$Out\data"
$env:VDM_PIPE_NAME = 'vdm-ui-tray-' + [guid]::NewGuid().ToString('N')
$env:VDM_CORE_PATH = "$root\target\debug\vdmcore.exe"
$env:VDM_UI_PATH = "$root\ui\Velocity.App\bin\Debug\net10.0-windows\Velocity.exe"
$env:VDM_NO_TRAY = '1'
$env:VDM_LANGUAGE = 'en'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public static class T {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr d, uint f);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr m);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetMenuStringW(IntPtr m, uint i, StringBuilder s, int n, uint f);
  // The lines of an open Windows menu; "" is a separator. 0x1E1 = MN_GETHMENU.
  public static string[] Rows(IntPtr w) { var m = SendMessage(w, 0x1E1, IntPtr.Zero, IntPtr.Zero); var l = new string[Math.Max(0, GetMenuItemCount(m))]; for (uint i = 0; i < l.Length; i++) { var s = new StringBuilder(300); GetMenuStringW(m, i, s, 300, 0x400); l[i] = s.ToString().Replace("&&", "&"); } return l; }
  public static IntPtr Menu(uint pid) { IntPtr h = IntPtr.Zero; while ((h = FindWindowEx(IntPtr.Zero, h, "#32768", null)) != IntPtr.Zero) { uint p; GetWindowThreadProcessId(h, out p); if (p == pid) return h; } return IntPtr.Zero; }
  public struct R { public int L, T, Rr, B; }
  public static uint Front() { uint p; GetWindowThreadProcessId(GetForegroundWindow(), out p); return p; }
  public static IntPtr Icon(uint pid) { IntPtr h = IntPtr.Zero; while ((h = FindWindowEx(IntPtr.Zero, h, null, "VelocityDownloadTray")) != IntPtr.Zero) { uint p; GetWindowThreadProcessId(h, out p); if (p == pid) return h; } return IntPtr.Zero; }
}
"@
$AE = [System.Windows.Automation.AutomationElement]; $TS = [System.Windows.Automation.TreeScope]; $PC = [System.Windows.Automation.PropertyCondition]
$WP = [System.Windows.Automation.WindowPattern]::Pattern

# Talks to the service as the browser's helper does. Arguments: one JSON request each.
@'
const { connect } = require('net'), fs = require('fs');
const s = connect('\\\\.\\pipe\\' + process.env.VDM_PIPE_NAME), wait = {}; let id = 1, b = Buffer.alloc(0);
const call = (r) => new Promise((k) => { const i = id++; wait[i] = k; const p = Buffer.from(JSON.stringify({ ...r, id: i })), h = Buffer.alloc(4); h.writeUInt32LE(p.length); s.write(Buffer.concat([h, p])); });
s.on('data', (d) => { b = Buffer.concat([b, d]); while (b.length >= 4 && b.length >= 4 + b.readUInt32LE()) { const n = b.readUInt32LE(), m = JSON.parse(b.subarray(4, 4 + n)); b = b.subarray(4 + n); if (wait[m.id]) wait[m.id](m); } });
(async () => {
  await call({ type: 'hello', token: fs.readFileSync(process.env.VDM_DATA_DIR + '/ipc.token', 'utf8').trim(), client: 'test', protocol: 1 });
  for (const line of fs.readFileSync(process.argv[2], 'utf8').trim().split('\n')) {
    let r = JSON.parse(line);
    if (r.type === 'change_settings') { const v = (await call({ type: 'get_settings' })).result; Object.assign(v, r.set); r = { type: 'set_settings', settings: v }; }
    const a = await call(r); if (!a.ok) { console.log(JSON.stringify(a)); process.exitCode = 1; }
  }
  process.exit();
})();
'@ | Set-Content -Encoding ascii "$Out\call.cjs"
function Call([object[]]$requests) {
    $requests | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 6 } | Set-Content -Encoding ascii "$Out\requests.txt"
    $r = node "$Out\call.cjs" "$Out\requests.txt"; if ($LASTEXITCODE) { throw "service: $r" }
}
function Add-Request($name, $size, $rate, $more = @{}) { @{ file_name = $name; url = "http://127.0.0.1:$Port/file/${size}?seed=9&rate=$rate&name=$name"; dest_dir = "$Out\files" } + $more }
# Two links at the same moment start two: one of them gives way after 3 seconds.
function App {
    $all = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($core.Id) AND Name='Velocity.exe'")
    if ($all.Count -gt 1 -and -not $script:two) { $script:two = $true; Write-Host "   ($($all.Count) started, waiting for one to give way)" }
    if ($all.Count -eq 1) { $all[0] }
}
function Tops { if ($script:app) { @($AE::RootElement.FindAll($TS::Children, (New-Object $PC($AE::ProcessIdProperty, [int]$script:app.ProcessId)))) } }
function Win($id) { @(Tops | Where-Object { $_.Current.AutomationId -eq $id }) }
function Main { @(Tops | Where-Object { $_.Current.Name -like 'Velocity Download Manager*' }) }
function Until($what, [scriptblock]$test, $seconds = 15) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) { if (& $test) { "ok: $what"; return }; Start-Sleep -Milliseconds 150 }
    Tops | ForEach-Object { "   open: '$($_.Current.Name)' $($_.Current.ClassName)" } | Out-Host
    throw "FAILED: $what"
}
function Check($what, $ok) { if (-not $ok) { throw "FAILED: $what" }; "ok: $what" }
function Press($window, $id) { $window.FindFirst($TS::Descendants, (New-Object $PC($AE::AutomationIdProperty, $id))).GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }
function Picture([IntPtr]$h, $name) {
    $r = New-Object T+R; $null = [T]::GetWindowRect($h, [ref]$r)
    $b = New-Object Drawing.Bitmap ($r.Rr - $r.L), ($r.B - $r.T); $g = [Drawing.Graphics]::FromImage($b); $d = $g.GetHdc()
    $null = [T]::PrintWindow($h, $d, 2); $g.ReleaseHdc($d); $b.Save("$Out\$name.png"); $g.Dispose(); $b.Dispose()
}
# Clicks the icon and returns the menu window.
function Open-Menu {
    $null = [T]::PostMessage([T]::Icon($script:app.ProcessId), 0x8001, [IntPtr]1, [IntPtr]0x202)
    $end = (Get-Date).AddSeconds(5)
    while ((Get-Date) -lt $end) { Start-Sleep -Milliseconds 200; $m = [T]::Menu($script:app.ProcessId); if ($m -ne [IntPtr]::Zero) { Start-Sleep -Milliseconds 300; return $m } }
    throw 'FAILED: the tray menu did not open'
}
# Down to the line, then Enter: separators are skipped by Windows.
function Choose($menu, $like) {
    $lines = @([T]::Rows($menu) | Where-Object { $_ }); $n = 0
    while ($n -lt $lines.Count -and $lines[$n] -notlike $like) { $n++ }
    if ($n -eq $lines.Count) { throw "FAILED: no '$like' in the tray menu ($($lines -join ' | '))" }
    for ($i = 0; $i -le $n; $i++) { $null = [T]::PostMessage($menu, 0x100, [IntPtr]0x28, [IntPtr]0) }
    $null = [T]::PostMessage($menu, 0x100, [IntPtr]0x0D, [IntPtr]0)
}

$script:app = $null
$srv = Start-Process "$root\target\debug\vdm-testserver.exe" "--addr 127.0.0.1:$Port" -PassThru -WindowStyle Hidden
$core = Start-Process $env:VDM_CORE_PATH -PassThru -WindowStyle Hidden
try {
    $end = (Get-Date).AddSeconds(10); while (-not (Test-Path "$Out\data\ipc.token") -and (Get-Date) -lt $end) { Start-Sleep -Milliseconds 100 }
    Start-Sleep -Milliseconds 300

    # The browser catches a download; Velocity is not open.
    Call @(@{ type = 'browser_add'; add = (Add-Request 'first&film.mkv' 90000000 100000) })
    Until 'Velocity started by the service' { $script:app = App; $script:app }
    Until 'the question is there' { (Win 'DownloadInfoWindow').Count -eq 1 } 20
    Check 'the main window is not' ((Main).Count -eq 0)
    $ask = (Win 'DownloadInfoWindow')[0]
    Check 'the question stays above other programs' $ask.GetCurrentPattern($WP).Current.IsTopmost
    Check 'the keyboard stays in the other program' ([T]::Front() -ne $script:app.ProcessId)
    # A second one while the first question is open.
    Call @(@{ type = 'browser_add'; add = (Add-Request 'second.mp4' 9000000 100000) })
    Until 'two questions at once' { (Win 'DownloadInfoWindow').Count -eq 2 }
    Start-Sleep -Milliseconds 800
    foreach ($w in (Win 'DownloadInfoWindow')) { Press $w 'StartButton' }
    Until 'two download windows' { (Win 'ProgressWindow').Count -eq 2 }
    Check 'still no main window' ((Main).Count -eq 0)
    Picture ([IntPtr](Win 'ProgressWindow')[0].Current.NativeWindowHandle) 'download'

    # One hidden: its name only. Two: "Restore all" too.
    $film = Win 'ProgressWindow' | Where-Object { $_.Current.Name -like '*film*' }
    Press $film 'TrayButton'
    Until 'the film is hidden' { (Win 'ProgressWindow').Count -eq 1 -and [T]::Icon($script:app.ProcessId) -ne [IntPtr]::Zero }
    $m = Open-Menu
    Check 'one line for one download' ([T]::Rows($m).Count -eq 1)
    Choose $m '*% first&film.mkv'
    Until 'back by its line, the icon is gone' { (Win 'ProgressWindow').Count -eq 2 -and [T]::Icon($script:app.ProcessId) -eq [IntPtr]::Zero }
    foreach ($w in (Win 'ProgressWindow')) { Press $w 'TrayButton'; Start-Sleep -Milliseconds 300 }
    Until 'nothing left on the screen' { (Win 'ProgressWindow').Count -eq 0 -and (Main).Count -eq 0 }
    $m = Open-Menu
    $lines = [T]::Rows($m)
    $lines | ForEach-Object { "   | $_" }
    Check 'restore all, a separator and two downloads' ($lines.Count -eq 4 -and $lines[0] -like 'Restore all*' -and $lines[1] -eq '' -and @($lines -like '*% *').Count -eq 2)
    Picture $m 'menu'
    Choose $m 'Restore all*'
    Until 'both back' { (Win 'ProgressWindow').Count -eq 2 }
    foreach ($w in (Win 'ProgressWindow')) { Press $w 'TrayButton'; Start-Sleep -Milliseconds 300 }

    # Starting Velocity shows the main window; closing it leaves the tray.
    $again = Start-Process $env:VDM_UI_PATH -PassThru
    Until 'main window opened by the user' { (Main).Count -eq 1 }
    Until 'by the Velocity that was running' { $again.HasExited }
    (Main)[0].GetCurrentPattern($WP).Close()
    Until 'main window closed, downloads still in the tray' { (Main).Count -eq 0 -and [T]::Icon($script:app.ProcessId) -ne [IntPtr]::Zero }

    Until 'finished while hidden: only "Download complete"' { (Win 'CompleteWindow').Count -eq 1 -and (Main).Count -eq 0 } 60
    (Win 'CompleteWindow')[0].GetCurrentPattern($WP).Close()
    # The film is taken back, paused and closed: nothing left to do.
    Choose (Open-Menu) '*film*'
    Until 'the film is back' { (Win 'ProgressWindow').Count -eq 1 }
    Press (Win 'ProgressWindow')[0] 'CancelButton'
    $p = Get-Process -Id $script:app.ProcessId
    Until 'Velocity ended with the last window' { $p.HasExited }

    # Several links at once, then a stream: these questions come alone as well.
    foreach ($case in @(
            @{ title = '2 downloads*'; adds = @((Add-Request 'a.zip' 5000 100000), (Add-Request 'b.zip' 5000 100000)) },
            @{ title = '*stream*'; adds = @(@{ url = "http://127.0.0.1:$Port/none/list.m3u8" }) })) {
        $script:app = $null
        Call @($case.adds | ForEach-Object { @{ type = 'browser_add'; add = $_ } })
        Until 'Velocity started again' { $script:app = App; $script:app }
        Until "'$($case.title)' is there" { @(Tops | Where-Object { $_.Current.Name -like $case.title }).Count -eq 1 } 20
        Start-Sleep -Milliseconds 500
        Check 'alone, above others, without the keyboard' ((Main).Count -eq 0 -and [T]::Front() -ne $script:app.ProcessId)
        $p = Get-Process -Id $script:app.ProcessId
        @(Tops | Where-Object { $_.Current.Name -like $case.title })[0].GetCurrentPattern($WP).Close()
        Until 'Velocity ended after the question' { $p.HasExited }
    }

    # A queue starts while Velocity is not open.
    $script:app = $null
    Call @(
        @{ type = 'stop_queue'; queue_id = 'main' },
        (Add-Request 'night-one.bin' 7000000 100000 @{ type = 'add'; start = $true; queue_id = 'main' }),
        (Add-Request 'night-two.bin' 9000000 100000 @{ type = 'add'; start = $true; queue_id = 'main' }),
        @{ type = 'start_queue'; queue_id = 'main' })
    Until 'Velocity started for the queue' { $script:app = App; $script:app }
    Until 'the arrow icon is there' { [T]::Icon($script:app.ProcessId) -ne [IntPtr]::Zero } 20
    Check 'without any window' (-not @(Tops | Where-Object { -not $_.Current.IsOffscreen }).Count)
    Choose (Open-Menu) '*% night-*.bin'
    Until 'a queue download opened from the icon' { (Win 'ProgressWindow').Count -eq 1 }
    Press (Win 'ProgressWindow')[0] 'TrayButton'
    $p = Get-Process -Id $script:app.ProcessId
    Until 'Velocity ended with the queue' { $p.HasExited } 40
    Check 'both files are there' ((Get-Item "$Out\files\night-*.bin").Count -eq 2)
    'ui-tray: passed.'
} finally {
    # Only what this script started.
    if ($script:app) { Stop-Process -Id $script:app.ProcessId -Force -ErrorAction SilentlyContinue }
    Stop-Process -Id $core.Id, $srv.Id -Force -ErrorAction SilentlyContinue
}
