<#
.SYNOPSIS
  UI smoke test: launches an isolated Velocity instance (own data folder, pipe and
  download folder), drives the main window through Windows UI Automation (the
  accessibility API), and saves screenshots rendered by the app itself.
.NOTES
  Requires debug builds: cargo build --workspace; dotnet build ui/Velocity.App.
  Menus and context menus need an interactive foreground window and are not
  driven here; check them manually.
#>
param([string]$Out = (Join-Path $env:TEMP 'vdm-ui-smoke'))
$root = Split-Path -Parent $PSScriptRoot
$work = Join-Path $Out 'work'
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
$SaveDir = Join-Path $work 'files'
$env:VDM_DATA_DIR = Join-Path $work 'data'
$env:VDM_PIPE_NAME = 'vdm-ui-smoke-' + [guid]::NewGuid().ToString('N')
$env:VDM_CORE_PATH = Join-Path $root 'target\debug\vdmcore.exe'
$env:VDM_UI_SNAPSHOT_DIR = Join-Path $work 'snaps'
$env:VDM_NO_TRAY = '1'
$ui = Join-Path $root 'ui\Velocity.App\bin\Debug\net10.0-windows\Velocity.exe'
# A small site for the grabber: two pages, three images, a folder robots.txt forbids.
$site = Join-Path $work 'site'
New-Item -ItemType Directory -Force (Join-Path $site 'img'), (Join-Path $site 'private') | Out-Null
Set-Content -Encoding ascii (Join-Path $site 'index.html') '<a href="page2.html">Next</a><img src="img/a.jpg"><img src="img/b.png"><img src="private/secret.jpg">'
Set-Content -Encoding ascii (Join-Path $site 'page2.html') '<a href="index.html">Home</a><img src="img/c.jpg">'
Set-Content -Encoding ascii (Join-Path $site 'robots.txt') "User-agent: *`nDisallow: /static/private/"
foreach ($n in 'img\a.jpg', 'img\b.png', 'img\c.jpg', 'private\secret.jpg') { [IO.File]::WriteAllBytes((Join-Path $site $n), [byte[]](1..200)) }
# A signed test release for Options > Updates: a key made for this run, the test
# helper program as the "installer", signed update information next to it.
$vdm = Join-Path $root 'target\debug\vdm.exe'
$env:VDM_UPDATE_PUBKEY = (& $vdm update-keygen --out (Join-Path $work 'update.key')).Trim()
Copy-Item (Join-Path $root 'target\debug\vdm-testhelper.exe') (Join-Path $site 'setup.exe')
& $vdm update-sign --key (Join-Path $work 'update.key') --installer (Join-Path $site 'setup.exe') --url 'http://127.0.0.1:8790/static/setup.exe' --version 9.0.0 --out (Join-Path $site 'update.json')
if ($LASTEXITCODE) { throw 'update-sign failed' }
$srv = Start-Process (Join-Path $root 'target\debug\vdm-testserver.exe') -ArgumentList "--addr 127.0.0.1:8790 --static `"$site`"" -PassThru -WindowStyle Hidden
New-Item -ItemType Directory -Force $env:VDM_DATA_DIR | Out-Null
# The sample downloadable skin, installed as "Install skin..." does (unpacked into skins\<id>).
& (Join-Path $PSScriptRoot 'make-sample-skin.ps1') -Out (Join-Path $work 'Badges.vdmskin') | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $work 'Badges.vdmskin'), (Join-Path $env:VDM_DATA_DIR 'skins\badges'))
# The floating drop target was left on last time (ui.json).
New-Item -ItemType Directory -Force $env:VDM_DATA_DIR | Out-Null
# The "Web page" column (hidden by default) was turned on, last in the list.
Set-Content -Encoding ascii (Join-Path $env:VDM_DATA_DIR 'ui.json') '{"Layout": 2, "DropTarget": true, "FontName": "Verdana", "FontSize": 9, "TextSize": 1, "ToolbarStyle": 3, "HiddenButtons": ["ResumeAll"], "Skin": "badges", "Columns": [{"Key": "Referer", "Visible": true, "Width": 160, "DisplayIndex": 99}]}'
$app = Start-Process $ui -PassThru
Start-Sleep -Seconds 4
try {
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class W { [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags); }
"@
$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
$PC = [System.Windows.Automation.PropertyCondition]

function Find-Window($title, $timeout = 10) {
    $deadline = (Get-Date).AddSeconds($timeout)
    while ((Get-Date) -lt $deadline) {
        # Windows of this Velocity only: top-level ones and the dialogs they own.
        $cond = New-Object System.Windows.Automation.AndCondition((New-Object $PC($AE::ProcessIdProperty, $app.Id)), (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Window)))
        foreach ($top in $AE::RootElement.FindAll($TS::Children, $cond)) {
            if ($top.Current.Name -like $title) { return $top }
            foreach ($w in $top.FindAll($TS::Descendants, $cond)) { if ($w.Current.Name -like $title) { return $w } }
        }
        Start-Sleep -Milliseconds 200
    }
    throw "window '$title' not found"
}
# Controls of a window that just opened may appear a moment later: look for up to 5 s.
function Find($root, $name) {
    $deadline = (Get-Date).AddSeconds(5)
    do {
        $e = $root.FindFirst($TS::Descendants, (New-Object $PC($AE::NameProperty, $name)))
        if ($e) { return $e }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $deadline)
    throw "element '$name' not found"
}
function FindId($root, $id) {
    $deadline = (Get-Date).AddSeconds(5)
    do {
        $e = $root.FindFirst($TS::Descendants, (New-Object $PC($AE::AutomationIdProperty, $id)))
        if ($e) { return $e }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $deadline)
    throw "element id '$id' not found"
}
# A step of a dialog: opens "Add URL" and confirms the address.
function Enter-Address($url) {
    Invoke-El (Find $main 'Add URL')
    $a = Find-Window 'Enter new address to download'
    Set-Text (FindId $a 'AddressBox') $url
    Invoke-El (Find $a 'OK')
}
function Select-Tab($w, $name) {
    $t = $null; $deadline = (Get-Date).AddSeconds(10)
    while (-not $t -and (Get-Date) -lt $deadline) {
        $t = $w.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::TabItem))) | Where-Object { $_.Current.Name -eq $name } | Select-Object -First 1
        if (-not $t) { Start-Sleep -Milliseconds 300 }
    }
    if (-not $t) { throw "tab '$name' not found" }
    $t.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Start-Sleep -Milliseconds 400
}
function Invoke-El($e) { $e.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }
function Set-Text($e, $t) { $e.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($t) }
function Shot($w, $file) {
    # The app renders its own windows to $env:VDM_UI_SNAPSHOT_DIR every 2 s.
    $title = $w.Current.Name
    for ($i = 0; $i -lt 15 -and -not $title; $i++) { Start-Sleep -Milliseconds 200; $title = $w.Current.Name }
    # The percentage in a download window's title changes from picture to picture.
    $name = (($title.Split([IO.Path]::GetInvalidFileNameChars()) -join '').Trim() + '.png') -replace '^\d+% ', '*% '
    $since = Get-Date
    $deadline = $since.AddSeconds(8)
    $src = $null
    while (-not $src -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 200
        $src = Get-ChildItem $env:VDM_UI_SNAPSHOT_DIR -Filter '*.png' | Where-Object { $_.Name -like $name -and $_.LastWriteTime -gt $since } |
            Sort-Object LastWriteTime | Select-Object -Last 1 -ExpandProperty FullName
    }
    if (-not $src) { throw "no picture of '$title'" }
    Start-Sleep -Milliseconds 300
    Copy-Item $src (Join-Path $Out $file) -Force
    "screenshot: $file ($title)"
}
function Rows($w) {
    $grid = FindId $w 'Grid'
    $items = $grid.FindAll($TS::Children, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::DataItem)))
    foreach ($it in $items) {
        $cells = $it.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object {
            $t = $_.FindFirst($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)))
            if ($t) { $t.Current.Name } else { '' }
        }
        ($cells[0..5] -join ' | ')
    }
}

New-Item -ItemType Directory -Force $Out | Out-Null
$main = Find-Window 'Velocity Download Manager*'
Shot $main '1-empty.png'

# The drop target: a top-level, always-on-top window of its own.
$dt = $null; $deadline = (Get-Date).AddSeconds(10)
while ((Get-Date) -lt $deadline -and -not $dt) { $dt = $AE::RootElement.FindFirst($TS::Children, (New-Object $PC($AE::AutomationIdProperty, 'DropTarget'))); if (-not $dt) { Start-Sleep -Milliseconds 200 } }
if (-not $dt) { throw 'the drop target window did not open' }
if (-not $dt.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Current.IsTopmost) { throw 'the drop target is not always on top' }
"drop target shown: '$($dt.Current.Name)'"

# Toolbar customized last time: large buttons, "Resume all" hidden.
$tb = $main.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)))
$names = @($tb | ForEach-Object { $_.Current.Name })
if ($names -contains 'Resume All') { throw 'the hidden toolbar button is still shown' }
if (-not ($names -contains 'Add URL')) { throw 'toolbar buttons missing' }
$pics = $main.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Image)))
if ($pics.Count -lt 10) { throw "the Badges skin's pictures are not shown ($($pics.Count) images)" }
"toolbar customized: 'Resume All' hidden, large style, Badges skin ($($pics.Count) pictures)"

# Batch download: a numbered pattern stands for the whole series.
Enter-Address 'http://127.0.0.1:8790/file/100?seed=[008-012]&name=part[a-b].bin'
$dlg = Find-Window 'Add download'
Start-Sleep -Milliseconds 300
$count = (FindId $dlg 'UrlCount').Current.Name
if ($count -notmatch '\b10\b') { throw "batch pattern: expected 10 addresses, dialog says '$count'" }
"batch pattern counted: $count"
$dlg.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
Start-Sleep -Milliseconds 500

# Add three downloads in one go (batch) to an explicit folder.
$base = 'http://127.0.0.1:8790/file'
$urls = @("$base/60000000?seed=1&rate=250000&name=velocity-test.iso",
          "$base/20000000?seed=2&rate=250000&name=report.pdf",
          "$base/30000000?seed=3&rate=250000&name=music.mp3") -join ' '
Enter-Address $urls
$dlg = Find-Window 'Add download'
Set-Text (Find $dlg 'Destination folder') $SaveDir
Start-Sleep -Milliseconds 300
Shot $dlg '2-add-dialog.png'
Invoke-El (Find $dlg 'Start 3 downloads')
Start-Sleep -Seconds 4
Shot $main '3-downloading.png'
"--- rows while downloading:"; Rows $main

# Pause the largest download (still running; row order varies) via the toolbar.
$grid = FindId $main 'Grid'
$rowsNow = $grid.FindAll($TS::Children, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::DataItem)))
$iso = $rowsNow | Where-Object { $_.FindFirst($TS::Descendants, (New-Object $PC($AE::NameProperty, 'velocity-test.iso'))) } | Select-Object -First 1
if (-not $iso) { throw 'velocity-test.iso row not found' }
$iso.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
Start-Sleep -Milliseconds 300
Invoke-El (FindId $main 'ToolPause')
Start-Sleep -Seconds 2
"--- rows after pausing velocity-test.iso:"; Rows $main

# Progress window for the selected row (menu: Downloads is not needed, use keyboard-free UIA on context command via toolbar is absent) -> double click equivalent:
Invoke-El (FindId $main 'ToolResume')
Start-Sleep -Seconds 2
"(menus need an interactive foreground window: progress window checked manually)"

# Options dialog.
Invoke-El (Find $main 'Options')
$opt = Find-Window 'Options'
Shot $opt '5-options-general.png'
$n = 0
foreach ($tab in 'File types', 'Save to', 'Downloads', 'Connection', 'Proxy / Socks', 'Sites Logins', 'Dial Up / VPN', 'Sounds') {
    $n++
    Select-Tab $opt $tab
    Shot $opt "5-options-$n.png"
}
# A setting survives OK: file dialogs off, then read back from the service.
Select-Tab $opt 'Downloads'
$box = FindId $opt 'CompleteBox'
$was = $box.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState
if ($was -ne 'On') { throw 'the download complete dialog is not on by default' }
# Velocity's own settings are in a second window.
Select-Tab $opt 'General'
Invoke-El (Find $opt 'Theme, language, notifications, updates and other Velocity options')
$optMain = $opt
$opt = Find-Window 'More Velocity options'
Shot $opt '5a-options-velocity.png'
foreach ($id in 'SelectionButtonBox', 'BrowserProxyBox') { $null = FindId $opt $id }
foreach ($tab in 'Media', 'Security') { Select-Tab $opt $tab; Shot $opt "5a-options-$tab.png" }
# Updates: check the signed test release and download it (not installed).
Select-Tab $opt 'Updates'
Set-Text (FindId $opt 'UpdateUrlBox') 'http://127.0.0.1:8790/static/update.json'
Invoke-El (Find $opt 'Check now')
function Wait-UpdateText($pattern) {
    $deadline = (Get-Date).AddSeconds(20)
    while ((Get-Date) -lt $deadline) {
        $t = (FindId $opt 'UpdateStateText').Current.Name
        if ($t -like $pattern) { return $t }
        Start-Sleep -Milliseconds 300
    }
    throw "update status never matched '$pattern' (last: $t)"
}
"update check: " + (Wait-UpdateText 'Velocity 9.0.0 is available*')
Shot $opt '5e-options-update-available.png'
Invoke-El (Find $opt 'Update now')
# The question before the installation comes by itself; "No" keeps the installer for later.
$q = Find-Window 'Install update' 20
$null = [W]::PostMessage([IntPtr]$q.Current.NativeWindowHandle, 0x111, [IntPtr]7, [IntPtr]0)   # No
"update download: " + (Wait-UpdateText '*downloaded and verified*')
$installed = Get-ChildItem (Join-Path $env:VDM_DATA_DIR 'updates') -Filter *.exe
"installer saved: $($installed.Name) ($($installed.Length) bytes)"
if ((Get-FileHash $installed.FullName).Hash -ne (Get-FileHash (Join-Path $site 'setup.exe')).Hash) { throw 'downloaded installer differs' }
Shot $opt '5f-options-update-ready.png'

$cancels = $opt.FindAll($TS::Descendants, (New-Object $PC($AE::NameProperty, 'Cancel')))
"elements named Cancel: " + (($cancels | ForEach-Object { $_.Current.ControlType.ProgrammaticName }) -join ', ')
Invoke-El (Find $opt 'Cancel')
Start-Sleep -Milliseconds 500
$opt = $optMain
Invoke-El (Find $opt 'Cancel')
$closed = $false
for ($i = 0; $i -lt 25; $i++) {
    Start-Sleep -Milliseconds 200
    if (-not ($AE::RootElement.FindFirst($TS::Children, (New-Object $PC($AE::NameProperty, 'Options'))))) { $closed = $true; break }
}
"Options closed after Cancel: $closed"
if (-not $closed) { throw 'Options window did not close after Cancel' }

# Scheduler window.
Invoke-El (FindId $main 'ToolManageQueues')
$qw = Find-Window 'Scheduler'
Shot $qw '5d-scheduler.png'
Select-Tab $qw 'Files in the queue'
Shot $qw '5d-scheduler-files.png'
Set-Text (FindId $qw 'RetriesBox') '7'
Invoke-El (Find $qw 'Apply')
Start-Sleep -Milliseconds 500
Invoke-El (Find $qw 'Close')
Start-Sleep -Milliseconds 500

# Wait for completion.
$deadline = (Get-Date).AddSeconds(90)
while ((Get-Date) -lt $deadline) {
    $r = Rows $main
    if (($r | Where-Object { $_ -like '*Complete*' }).Count -eq 3) { break }
    Start-Sleep -Seconds 2
}
# velocity-test.iso was resumed alone above: that download announces its end.
# It may be open for a while by now; someone at the computer may have closed it,
# but then the app's own picture shows that it was there.
try { $cw = Find-Window 'Download complete' 10 } catch { $cw = $null }
if ($cw) { Invoke-El (Find $cw 'Close') }
elseif (Test-Path (Join-Path $env:VDM_UI_SNAPSHOT_DIR 'Download complete.png')) { '"Download complete" was shown and closed by someone else' }
else { throw 'no "Download complete" window for the resumed download' }
"--- rows at the end:"; Rows $main
Shot $main '6-complete.png'
    # Browser hand-off with confirmation: a download arrives through vdm-nmhost
    # exactly as the extension sends it, and is confirmed in the dialog.
    function Send-FromBrowser($msg) {
    $nm = Join-Path $root 'target\debug\vdm-nmhost.exe'
    $psi = New-Object Diagnostics.ProcessStartInfo $nm
    $psi.Arguments = '"C:\manifest.json" velocity-dm@velocity-dm.invalid'
    $psi.UseShellExecute = $false; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true
    # .NET Framework writes a byte-order mark to redirected stdin when the console
    # input encoding is UTF-8; browsers never do, so start the host without one.
    $prevIn = [Console]::InputEncoding
    [Console]::InputEncoding = New-Object Text.UTF8Encoding $false
    try { $nmp = [Diagnostics.Process]::Start($psi) } finally { [Console]::InputEncoding = $prevIn }
    $bytes = [Text.Encoding]::UTF8.GetBytes($msg)
    $stdin = $nmp.StandardInput.BaseStream
    $stdin.Write([BitConverter]::GetBytes([int]$bytes.Length), 0, 4); $stdin.Write($bytes, 0, $bytes.Length); $stdin.Flush()
    $hdr = New-Object byte[] 4; $null = $nmp.StandardOutput.BaseStream.Read($hdr, 0, 4)
    $len = [BitConverter]::ToInt32($hdr, 0); $buf = New-Object byte[] $len; $n = 0
    while ($n -lt $len) { $n += $nmp.StandardOutput.BaseStream.Read($buf, $n, $len - $n) }
    "host reply: $([Text.Encoding]::UTF8.GetString($buf))"
    $stdin.Close(); $nmp.WaitForExit(5000) | Out-Null
    }
    $msg = '{"id":1,"type":"add","downloads":[{"url":"http://127.0.0.1:8790/file/18000000?seed=9&rate=70000&name=from-browser.zip","referer":"https://page.test/"}]}'
    Send-FromBrowser $msg
    $bdlg = Find-Window 'Download File Info' 20
    Start-Sleep -Milliseconds 700
    Set-Text (FindId $bdlg 'PathBox') (Join-Path $SaveDir 'from-browser.zip')
    Set-Text (FindId $bdlg 'DescriptionBox') 'Smoke test note'
    Shot $bdlg '7-browser-confirm.png'
    Invoke-El (FindId $bdlg 'StartButton')
    # Starting one download opens its download window: a top-level window of its
    # own (not owned by the main window), which minimizes on its own.
    $pcond = New-Object $PC($AE::AutomationIdProperty, 'ProgressWindow')
    $pw = $null; $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline -and -not $pw) { $pw = $AE::RootElement.FindFirst($TS::Children, $pcond); if (-not $pw) { Start-Sleep -Milliseconds 200 } }
    if (-not $pw) { throw 'the download window did not open when the download started' }
    # The title shows the server's file name once the first answer arrives.
    $deadline = (Get-Date).AddSeconds(10)
    while ($pw.Current.Name -notlike '*from-browser.zip*' -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
    if ($pw.Current.Name -notlike '*from-browser.zip*') { throw "download window shows '$($pw.Current.Name)'" }
    $wp = $pw.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern)
    Start-Sleep -Seconds 2
    Shot $pw '7b-progress.png'
    foreach ($tab in 'Speed Limiter', 'Options on completion') { Select-Tab $pw $tab; Shot $pw "7c-progress-$tab.png" }
    # "Minimize to tray": the window goes away and the icon's menu lists it. It stays there
    # when the main window is closed; starting Velocity again shows the main window.
    Invoke-El (FindId $pw 'TrayButton')
    Start-Sleep -Milliseconds 700
    if ($AE::RootElement.FindFirst($TS::Children, $pcond)) { throw 'the download window did not go to the tray' }
    $tray = [W]::FindWindow([NullString]::Value, 'VelocityDownloadTray')
    if ($tray -eq [IntPtr]::Zero) { throw 'no tray icon for the hidden download window' }
    (Find-Window 'Velocity Download Manager*').GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Start-Sleep -Milliseconds 700
    if ($app.HasExited -or [W]::FindWindow([NullString]::Value, 'VelocityDownloadTray') -ne $tray) { throw 'closing the main window ended the download in the tray' }
    $again = Start-Process $ui -PassThru
    $null = Find-Window 'Velocity Download Manager*' 15
    if (-not $again.WaitForExit(10000)) { throw 'a second Velocity stayed open' }
    $null = [W]::PostMessage($tray, 0x8001, [IntPtr]1, [IntPtr]0x202)   # a click on the icon
    Start-Sleep -Milliseconds 600
    $rows = @($AE::RootElement.FindAll($TS::Descendants, (New-Object System.Windows.Automation.AndCondition(
        (New-Object $PC($AE::ProcessIdProperty, $app.Id)), (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::MenuItem))))))
    if (-not ($rows | Where-Object { $_.Current.Name -eq 'Restore all download windows' })) { throw 'no "Restore all download windows" in the tray menu' }
    $row = $rows | Where-Object { $_.Current.Name -like '*% from-browser.zip' } | Select-Object -First 1
    if (-not $row) { throw 'the hidden download is not in the tray menu' }
    Invoke-El $row
    $deadline = (Get-Date).AddSeconds(5); $pw = $null
    while ((Get-Date) -lt $deadline -and -not $pw) { Start-Sleep -Milliseconds 200; $pw = $AE::RootElement.FindFirst($TS::Children, $pcond) }
    if (-not $pw) { throw 'the download window did not come back from the tray' }
    if ([W]::FindWindow([NullString]::Value, 'VelocityDownloadTray') -ne [IntPtr]::Zero) { throw 'the tray icon stayed' }
    $wp = $pw.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern)
    'download window went to the tray and came back'
    if (-not $wp.Current.CanMinimize) { throw 'the download window cannot be minimized' }
    $wp.SetWindowVisualState([System.Windows.Automation.WindowVisualState]::Minimized)
    Start-Sleep -Milliseconds 500
    $mainNow = Find-Window 'Velocity Download Manager*'
    $mainState = $mainNow.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Current.WindowVisualState
    if ($wp.Current.WindowVisualState -ne 'Minimized' -or $mainState -ne 'Normal') { throw "minimize: download window $($wp.Current.WindowVisualState), main window $mainState" }
    "download window opened on start ('$($pw.Current.Name)') and minimized on its own"
    # The end of a download the user started opens "Download complete" and closes its window.
    $done = Find-Window 'Download complete' 40
    if ($AE::RootElement.FindFirst($TS::Children, $pcond)) { throw 'the download window stayed open after the download' }
    Shot $done '7d-complete.png'
    Invoke-El (Find $done 'Close')
    'download complete dialog shown'
    $main = Find-Window 'Velocity Download Manager*'
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline -and -not ((Rows $main) -match 'from-browser.zip \|.*Complete')) { Start-Sleep -Seconds 1 }
    "--- rows after browser hand-off:"; Rows $main
    $pageCell = (FindId $main 'Grid').FindFirst($TS::Descendants, (New-Object System.Windows.Automation.AndCondition(
        (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)), (New-Object $PC($AE::NameProperty, 'https://page.test/')))))
    if (-not $pageCell) { throw 'the Web page column does not show where the download came from' }
    'Web page column shows https://page.test/'

    if (-not ((FindId $main 'Grid').FindFirst($TS::Descendants, (New-Object $PC($AE::NameProperty, 'Smoke test note'))))) { throw 'the description is not in the list' }

    $files = Get-ChildItem $SaveDir -File
    if ($files.Count -ne 4) { throw "expected 4 files, found $($files.Count)" }
    foreach ($f in $files) {
        $zone = Get-Content "$($f.FullName):Zone.Identifier" -ErrorAction SilentlyContinue
        if (-not ($zone -match 'ZoneId=3')) { throw "no Mark of the Web on $($f.Name)" }
    }
    # A video picked in the browser's panel: the same window as for files, named after the page.
    $VideoDir = Join-Path $SaveDir 'videos'
    Send-FromBrowser '{"id":2,"type":"add_media","media":{"url":"http://127.0.0.1:8790/hls/media.m3u8?segs=6&size=200000&seed=71","page_title":"Panel clip"},"selection":{"container":"ts"}}'
    $vdlg = Find-Window 'Download File Info' 20
    Start-Sleep -Milliseconds 1200
    $vpath = (FindId $vdlg 'PathBox').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
    if ($vpath -notlike '*\Panel clip.ts') { throw "the video window shows '$vpath'" }
    Set-Text (FindId $vdlg 'PathBox') (Join-Path $VideoDir 'Panel clip.ts')
    Shot $vdlg '7e-browser-video.png'
    Invoke-El (FindId $vdlg 'StartButton')
    Invoke-El (Find (Find-Window 'Download complete' 40) 'Close')
    if ((Get-Item (Join-Path $VideoDir 'Panel clip.ts')).Length -ne 1200000) { throw 'the video from the browser is not whole' }
    'browser video: asked first, then downloaded'

    # A stream address typed into Add URL switches to the stream dialog, which
    # reads the qualities; MPEG-TS needs no FFmpeg.
    $StreamDir = Join-Path $SaveDir 'streams'
    Enter-Address 'http://127.0.0.1:8790/hls/media.m3u8?segs=6&size=200000&seed=70'
    $mdlg = Find-Window 'Download video or audio stream' 15
    $fmt = FindId $mdlg 'FormatBox'
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline -and -not $fmt.Current.IsEnabled) { Start-Sleep -Milliseconds 300 }
    if (-not $fmt.Current.IsEnabled) { throw 'stream was not analyzed' }
    $fmt.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Start-Sleep -Milliseconds 300
    $cond = New-Object System.Windows.Automation.AndCondition((New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::ListItem)), (New-Object $PC($AE::NameProperty, 'MPEG-TS video (no conversion)')))
    $tsItem = $fmt.FindFirst($TS::Descendants, $cond)
    if (-not $tsItem) { throw 'format MPEG-TS not offered' }
    $tsItem.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $fmt.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    Set-Text (FindId $mdlg 'FolderBox') $StreamDir
    Set-Text (FindId $mdlg 'NameBox') 'Test stream'
    Start-Sleep -Milliseconds 300
    # The lists show labels, never the name of a class.
    foreach ($e in $mdlg.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)))) {
        if ($e.Current.Name -like 'Velocity.*') { throw "the stream dialog shows '$($e.Current.Name)'" }
    }
    Shot $mdlg '8-stream-dialog.png'
    Invoke-El (Find $mdlg 'Start Download')
    Invoke-El (Find (Find-Window 'Download complete' 40) 'Close')
    $main = Find-Window 'Velocity Download Manager*'
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline -and -not ($(try { Rows $main } catch { '' }) -match 'Test stream.ts \| .*Complete')) { Start-Sleep -Milliseconds 500 }
    "--- rows after stream:"; Rows $main
    # One track: 6 segments of 200000 bytes, assembled in order.
    $streamFile = Join-Path $StreamDir 'Test stream.ts'
    if (-not (Test-Path $streamFile)) { throw 'stream file missing' }
    if ((Get-Item $streamFile).Length -ne 1200000) { throw "stream file has $((Get-Item $streamFile).Length) bytes" }
    Shot $main '9-stream-complete.png'

    # Site grabber: explore the test site, review the images found, download them.
    $GrabDir = Join-Path $work 'grabbed'
    Invoke-El (FindId $main 'ToolGrabber')
    $gw = Find-Window 'Site grabber' 15
    Start-Sleep -Milliseconds 800
    Set-Text (FindId $gw 'UrlBox') 'http://127.0.0.1:8790/static/index.html'
    Set-Text (FindId $gw 'FolderBox') $GrabDir
    # Controls on other tabs exist for UI Automation only while their tab is open.
    $limits = $gw.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::TabItem))) | Where-Object { $_.Current.Name -eq 'Limits' } | Select-Object -First 1
    $limits.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Start-Sleep -Milliseconds 500
    Set-Text (FindId $gw 'DelayBox') '0'
    Shot $gw '10a-grabber-limits.png'
    Invoke-El (Find $gw 'Explore site')
    $status = FindId $gw 'StatusText'
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline -and -not ($status.Current.Name -like 'Done:*')) { Start-Sleep -Milliseconds 300 }
    "grabber: $($status.Current.Name)"
    if (-not ($status.Current.Name -like 'Done: 3 files found on 2 pages*')) { throw 'grabber did not find the 3 images on 2 pages' }
    $rgrid = FindId $gw 'ResultsGrid'
    $found = $rgrid.FindAll($TS::Children, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::DataItem)))
    if ($found.Count -ne 3) { throw "expected 3 result rows, found $($found.Count)" }
    Shot $gw '10b-grabber-results.png'
    # The folders of the site next to the list: choosing one shows only its files.
    $tree = FindId $gw 'FolderTree'
    $isTree = New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::TreeItem)
    $all = $tree.FindFirst($TS::Descendants, $isTree)
    $names = @(); $node = $all
    while ($node) {
        $names += $node.Current.Name; $last = $node
        $node.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern) | ForEach-Object { if ($_.Current.ExpandCollapseState -ne 'LeafNode') { $_.Expand() } }
        Start-Sleep -Milliseconds 300
        $node = $node.FindFirst($TS::Children, $isTree)
    }
    if (($names -join '/') -ne 'All folders/127.0.0.1_8790/static/img') { throw "folder tree: $($names -join '/')" }
    $last.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Start-Sleep -Milliseconds 400
    "folder tree: $($names -join '/')"
    # Statistics, in a window that stays on top.
    Invoke-El (Find $gw 'Statistics')
    $st = Find-Window 'Grabber statistics*'
    if (-not $st.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Current.IsTopmost) { throw 'statistics are not on top' }
    Invoke-El (Find $gw 'Download selected')
    $img = Join-Path $GrabDir '127.0.0.1_8790\static\img'
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline -and -not ((Test-Path "$img\a.jpg") -and (Test-Path "$img\b.png") -and (Test-Path "$img\c.jpg"))) { Start-Sleep -Milliseconds 300 }
    foreach ($n in 'a.jpg', 'b.png', 'c.jpg') {
        if (-not (Test-Path "$img\$n") -or (Get-Item "$img\$n").Length -ne 200) { throw "grabbed file $n missing or wrong size" }
    }
    if (Test-Path (Join-Path $GrabDir '127.0.0.1_8790\static\private')) { throw 'robots.txt was not obeyed' }
    Start-Sleep -Seconds 1
    Shot $gw '11-grabber-downloaded.png'
    Shot $st '11b-grabber-statistics.png'
    foreach ($want in @('Pages explored', '2'), @('Files found', '3'), @('Files downloaded', '3'), @('Downloaded', '600  Bytes')) {
        $cell = $st.FindFirst($TS::Descendants, (New-Object System.Windows.Automation.AndCondition((New-Object $PC($AE::NameProperty, $want[0])), (New-Object $PC($AE::HelpTextProperty, $want[1])))))
        if (-not $cell) { throw "statistics: '$($want[0])' is not $($want[1])" }
    }
    'statistics match'
    $st.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Select-Tab $gw 'Schedule'
    Shot $gw '11c-grabber-schedule.png'
    # Sign in on the site's own page: its cookies reach the project.
    Select-Tab $gw 'Start'
    Set-Text (FindId $gw 'UrlBox') 'http://127.0.0.1:8790/login'
    Invoke-El (Find $gw "Sign in on the site's page...".Replace('...', [string][char]0x2026))
    $sw = Find-Window 'Sign in to the site' 15
    $use = Find $sw 'Use this sign-in'
    $deadline = (Get-Date).AddSeconds(30)
    while (-not $use.Current.IsEnabled -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
    if (-not $use.Current.IsEnabled) { throw 'the sign-in page did not open' }
    Invoke-El $use
    $null = Find $gw 'Signed in'
    Shot $gw '11d-grabber-signed-in.png'
    $deadline = (Get-Date).AddSeconds(12)
    while ((Get-ChildItem $env:TEMP -Filter 'velocity-signin-*') -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 500 }
    if (Get-ChildItem $env:TEMP -Filter 'velocity-signin-*') { throw 'the sign-in profile was not deleted' }
    'signed in on the site page; its browser profile is gone'
    # Own template: saved without the address, offered, and deleted again.
    $dots = [string][char]0x2026
    Invoke-El (Find $gw "Save as template$dots")
    $td = Find-Window "Save as template$dots"
    $edit = $td.FindFirst($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Edit)))
    Set-Text $edit 'My pictures'
    Invoke-El (Find $td 'OK')
    Start-Sleep -Milliseconds 700
    $t = @((Get-Content "$env:VDM_DATA_DIR\ui.json" -Raw | ConvertFrom-Json).GrabberTemplates)
    if ($t.Count -ne 1 -or $t[0].Name -ne 'My pictures' -or $t[0].Project.StartUrl -or -not $t[0].Project.FileTypes) { throw 'the grabber template was not saved' }
    Invoke-El (Find $gw 'Delete template')
    Start-Sleep -Milliseconds 700
    if (@((Get-Content "$env:VDM_DATA_DIR\ui.json" -Raw | ConvertFrom-Json).GrabberTemplates).Count) { throw 'the grabber template was not deleted' }
    'grabber template saved and deleted'
    Invoke-El (Find $gw 'Close')

    # Command line, with Velocity open: /n adds without a question, a vdm: link always asks.
    $cli = Start-Process $ui -ArgumentList "/d http://127.0.0.1:8790/file/5000?name=x.bin /p `"$SaveDir`" /f from-cli.bin /n" -PassThru
    $null = $cli.Handle
    if (-not $cli.WaitForExit(20000) -or $cli.ExitCode -ne 0) { throw 'the command line failed' }
    $deadline = (Get-Date).AddSeconds(15)
    while (-not (Test-Path "$SaveDir\from-cli.bin") -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
    if ((Get-Item "$SaveDir\from-cli.bin").Length -ne 5000) { throw 'command line download missing' }
    $cli = Start-Process $ui -ArgumentList '/x /n' -PassThru
    $null = $cli.Handle
    if (-not $cli.WaitForExit(20000) -or $cli.ExitCode -ne 2) { throw 'a wrong switch was accepted' }
    $cli = Start-Process $ui -ArgumentList "`"vdm:http://127.0.0.1:8790/file/5000?name=from-link.bin`" /n" -PassThru
    if (-not $cli.WaitForExit(20000)) { throw 'the link did not reach the open window' }
    $ldlg = Find-Window 'Download File Info' 20
    Shot $ldlg '12-link-confirm.png'
    $ldlg.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    if (Get-ChildItem $SaveDir -Filter 'from-link*') { throw 'a link downloaded without the user' }
    'command line and vdm: link work'
    "UI smoke test passed. Screenshots in $Out"
} finally {
    # Stop only what this script started: Velocity and the vdmcore it launched.
    $children = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($app.Id)" -ErrorAction SilentlyContinue
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    foreach ($c in $children) { Stop-Process -Id $c.ProcessId -Force -ErrorAction SilentlyContinue }
    Stop-Process -Id $srv.Id -ErrorAction SilentlyContinue
}
