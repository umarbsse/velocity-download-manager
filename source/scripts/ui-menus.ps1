<#
.SYNOPSIS
  Checks the windows that open from the menus in an isolated Velocity: View >
  Font, Find next, a language file, and "Refresh download address" taking over the address the
  browser sends for the same file (through the real vdm-nmhost.exe).
.NOTES
  -Programs <folder> tests the programs there, such as out\stage of a release.
  Requires debug builds (cargo build --workspace; dotnet build ui/Velocity.App).
#>
param([string]$Out = (Join-Path $env:TEMP ('vdm-ui-menus-' + [guid]::NewGuid().ToString('N'))), [int]$Port = 8791, [string]$Programs)
$root = Split-Path -Parent $PSScriptRoot
$env:VDM_DATA_DIR = Join-Path $Out 'data'
$env:VDM_PIPE_NAME = 'vdm-ui-menus-' + [guid]::NewGuid().ToString('N')
$env:VDM_CORE_PATH = Join-Path $root 'target\debug\vdmcore.exe'
$env:VDM_UI_SNAPSHOT_DIR = Join-Path $Out 'snaps'
$env:VDM_NO_TRAY = '1'
New-Item -ItemType Directory -Force $env:VDM_DATA_DIR | Out-Null
# A language the user added: its text is shown, the others stay English.
New-Item -ItemType Directory -Force "$env:VDM_DATA_DIR\languages" | Out-Null
Set-Content -Encoding ascii "$env:VDM_DATA_DIR\languages\it.json" '{"code":"it","name":"Italiano","texts":{"Main_Tasks":"_Compiti"}}'
$env:VDM_LANGUAGE = 'it'
$ui = Join-Path $root 'ui\Velocity.App\bin\Debug\net10.0-windows\Velocity.exe'
$nmhost = Join-Path $root 'target\debug\vdm-nmhost.exe'
if ($Programs) { $ui = "$Programs\Velocity.exe"; $nmhost = "$Programs\vdm-nmhost.exe"; $env:VDM_CORE_PATH = "$Programs\vdmcore.exe" }
$srv = Start-Process (Join-Path $root 'target\debug\vdm-testserver.exe') -ArgumentList "--addr 127.0.0.1:$Port" -PassThru -WindowStyle Hidden
$app = Start-Process $ui -PassThru
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -Namespace Win -Name Msg -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);'
$AE = [System.Windows.Automation.AutomationElement]; $TS = [System.Windows.Automation.TreeScope]
$PC = [System.Windows.Automation.PropertyCondition]; $CT = [System.Windows.Automation.ControlType]
$IP = [System.Windows.Automation.InvokePattern]::Pattern; $EP = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$SP = [System.Windows.Automation.SelectionItemPattern]::Pattern; $VP = [System.Windows.Automation.ValuePattern]::Pattern
function Wait-For($what, $test, $seconds = 15) {
    $deadline = (Get-Date).AddSeconds($seconds)
    do { $r = & $test; if ($r) { return $r }; Start-Sleep -Milliseconds 200 } while ((Get-Date) -lt $deadline)
    throw "not found: $what"
}
function By($r, $prop, $value) { $r.FindFirst($TS::Descendants, (New-Object $PC($prop, $value))) }
function Window-Id($id) {
    foreach ($t in $AE::RootElement.FindAll($TS::Children, (New-Object $PC($AE::ProcessIdProperty, $app.Id)))) {
        if ($t.Current.AutomationId -eq $id) { return $t }
        $w = By $t $AE::AutomationIdProperty $id
        if ($w) { return $w }
    }
}
function Menu($top, $item) {
    $m = Wait-For "menu $top" { $main.FindFirst($TS::Descendants, (New-Object System.Windows.Automation.AndCondition((New-Object $PC($AE::ControlTypeProperty, $CT::MenuItem)), (New-Object $PC($AE::NameProperty, $top))))) }
    # A menu closes when another window has the focus: come to the front, open it again.
    $i = Wait-For "menu item $item" { if ("$($m.GetCurrentPattern($EP).Current.ExpandCollapseState)" -ne 'Expanded') { try { $main.SetFocus() } catch { }; $m.GetCurrentPattern($EP).Expand() }; By $m $AE::NameProperty $item } 5
    if (-not $i.Current.IsEnabled) { throw "menu item $item is disabled" }
    $i.GetCurrentPattern($IP).Invoke()
}
function Pick($box, $name) {
    $box.GetCurrentPattern($EP).Expand()
    $i = Wait-For $name { $box.FindFirst($TS::Descendants, (New-Object System.Windows.Automation.AndCondition((New-Object $PC($AE::ControlTypeProperty, $CT::ListItem)), (New-Object $PC($AE::NameProperty, $name))))) } 5
    $i.GetCurrentPattern($SP).Select()
    $box.GetCurrentPattern($EP).Collapse()
}
function Rows { (By $main $AE::AutomationIdProperty 'Grid').FindAll($TS::Children, (New-Object $PC($AE::ControlTypeProperty, $CT::DataItem))) }
function Selected-Name { foreach ($r in Rows) { if ($r.GetCurrentPattern($SP).Current.IsSelected) { foreach ($n in $names) { if (By $r $AE::NameProperty $n) { return $n } } } } }
try {
    $main = Wait-For 'main window' { $AE::RootElement.FindFirst($TS::Children, (New-Object $PC($AE::ProcessIdProperty, $app.Id))) } 20
    $names = 'one-report.bin', 'two.bin', 'three-report.bin'
    foreach ($n in $names) {
        # The address has "expired": the server refuses it.
        $p = Start-Process $ui -ArgumentList "/d http://127.0.0.1:$Port/nothing/$n /p `"$Out`" /f $n /a /n" -PassThru
        $null = $p.Handle; if (-not $p.WaitForExit(20000) -or $p.ExitCode) { throw "could not add $n" }
    }
    $null = Wait-For 'three downloads' { @(Rows).Count -eq 3 }

    $null = Wait-For 'the text of the added language' { By $main $AE::NameProperty 'Compiti' }
    'ok: language added by the user'

    # Font: applied and remembered.
    Menu 'View' ('Font' + [char]0x2026)
    $w = Wait-For 'font window' { Window-Id 'FontWindow' }
    Pick (By $w $AE::AutomationIdProperty 'FontName') 'Georgia'
    Pick (By $w $AE::AutomationIdProperty 'FontSize') '11'
    (By $w $AE::NameProperty 'OK').GetCurrentPattern($IP).Invoke()
    $null = Wait-For 'the font in ui.json' { if (-not (Test-Path "$env:VDM_DATA_DIR\ui.json")) { return }; $j = Get-Content "$env:VDM_DATA_DIR\ui.json" -Raw | ConvertFrom-Json; $j.FontName -eq 'Georgia' -and $j.FontSize -eq 11 } 5
    'ok: font chosen and saved'

    # Find next: goes through the matches, from the top again after the last.
    Menu 'Downloads' 'Find'
    (Wait-For 'search box' { By $main $AE::AutomationIdProperty 'SearchBox' }).GetCurrentPattern($VP).SetValue('report')
    $null = Wait-For 'two matches' { @(Rows).Count -eq 2 }
    $seen = @(); foreach ($i in 1..3) { Menu 'Downloads' 'Find next'; Start-Sleep -Milliseconds 300; $seen += Selected-Name }
    if ($seen[0] -eq $seen[1] -or $seen[0] -ne $seen[2] -or @($seen | Where-Object { $_ -notlike '*report*' })) { throw "find next: $($seen -join ', ')" }
    'ok: find next'

    # Refresh: the browser starts the same file again; its address is taken over.
    $file = Selected-Name
    Menu 'File' 'Refresh download address'
    $w = Wait-For 'refresh window' { Window-Id 'RefreshWindow' }
    Start-Sleep -Milliseconds 700
    $psi = New-Object Diagnostics.ProcessStartInfo $nmhost
    $psi.Arguments = '"C:\manifest.json" velocity-dm@velocity-dm.invalid'
    $psi.UseShellExecute = $false; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true
    $prevIn = [Console]::InputEncoding; [Console]::InputEncoding = New-Object Text.UTF8Encoding $false
    try { $nm = [Diagnostics.Process]::Start($psi) } finally { [Console]::InputEncoding = $prevIn }
    $bytes = [Text.Encoding]::UTF8.GetBytes("{`"id`":1,`"type`":`"add`",`"downloads`":[{`"url`":`"http://127.0.0.1:$Port/file/7000?name=$file`",`"file_name`":`"$file`"}]}")
    $in = $nm.StandardInput.BaseStream
    $in.Write([BitConverter]::GetBytes([int]$bytes.Length), 0, 4); $in.Write($bytes, 0, $bytes.Length); $in.Flush()
    $null = Wait-For 'refresh window closed' { -not (Window-Id 'RefreshWindow') }
    $in.Close(); $null = $nm.WaitForExit(5000)
    if (Window-Id 'DownloadInfoWindow') { throw 'the refreshed file was added a second time' }
    $null = Wait-For 'the refreshed file' { (Test-Path "$Out\$file") -and (Get-Item "$Out\$file").Length -eq 7000 }
    'ok: refreshed address taken from the browser'

    # Delete: list entry and file, to the Recycle Bin or for good; "Remove from list only" keeps the file.
    function In-Bin($name) { @($bin.Items() | Where-Object { $_.ExtendedProperty('System.Recycle.DeletedFrom') -eq $Out -and $_.Name -like "$([IO.Path]::GetFileNameWithoutExtension($name))*" }).Count }
    $bin = (New-Object -ComObject Shell.Application).Namespace(10)
    $names += 'kept-report.bin', 'gone-report.bin'
    foreach ($n in 'kept-report.bin', 'gone-report.bin') {
        $p = Start-Process $ui -ArgumentList "/d http://127.0.0.1:$Port/file/7000?name=$n /p `"$Out`" /f $n /n" -PassThru
        $null = $p.Handle; if (-not $p.WaitForExit(20000) -or $p.ExitCode) { throw "could not add $n" }
        $null = Wait-For $n { (Test-Path "$Out\$n") -and (@(Rows) | Where-Object { By $_ $AE::NameProperty $n }) }
    }
    foreach ($case in @(@('Delete', $false, $file, 1), @('Delete', $false, 'gone-report.bin', 0), @('Remove from list only', $true, 'kept-report.bin', 0))) {
        $before = @(Rows).Count; $file = $case[2]
        if (-not (Test-Path "$Out\$file")) { throw "test file $file is missing" }
        (@(Rows) | Where-Object { By $_ $AE::NameProperty $file }).GetCurrentPattern($SP).Select()
        Menu 'File' $case[0]
        if ($case[0] -eq 'Delete') {
            $box = Wait-For 'the question' { Window-Id 'DeleteDialog' }
            $check = (Wait-For 'the checkbox' { By $box $AE::AutomationIdProperty 'PermanentBox' }).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
            if ("$($check.Current.ToggleState)" -ne 'Off') { throw 'the checkbox must start empty' }
            if ($case[3] -eq 0) { $check.Toggle() }
            Start-Sleep -Milliseconds 2500 # a picture is taken every 2 s
            (By $box $AE::AutomationIdProperty 'DeleteButton').GetCurrentPattern($IP).Invoke()
        } else {
            $box = Wait-For 'the question' { By $main $AE::ClassNameProperty '#32770' }
            $null = [Win.Msg]::PostMessage([IntPtr]$box.Current.NativeWindowHandle, 0x111, [IntPtr]6, [IntPtr]::Zero) # WM_COMMAND, IDYES
        }
        $null = Wait-For "$file to leave the list" { @(Rows).Count -eq $before - 1 }
        if ((Test-Path "$Out\$file") -ne $case[1]) { throw "$($case[0]): $file on disk: $(Test-Path "$Out\$file")" }
        if ((In-Bin $file) -ne $case[3]) { throw "$($case[0]): $file in the Recycle Bin: $(In-Bin $file)" }
        "ok: $($case[0])$(if ($check -and $file -like 'gone*') { ' permanently (not in the Recycle Bin)' })"
    }
    'ui-menus: passed.'
} finally {
    # Stop only what this script started: Velocity and the vdmcore it launched.
    $children = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($app.Id)" -ErrorAction SilentlyContinue
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    foreach ($c in $children) { Stop-Process -Id $c.ProcessId -Force -ErrorAction SilentlyContinue }
    Stop-Process -Id $srv.Id -ErrorAction SilentlyContinue
}
