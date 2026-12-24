<#
.SYNOPSIS
  Finds user-interface text that bypasses translation. Starts an isolated
  Velocity in the pseudo-language (VDM_LANGUAGE=qps-ploc), where every
  translated string is accented and ends with middle dots and "]", then opens the main window,
  Add download, Options, Site grabber and Queues (every tab) and reads all
  visible text through UI Automation. Any text with letters but without the
  pseudo marker was not translated and is reported.
.NOTES
  Requires debug builds. Closed menus, combo-box lists and tooltips are not in
  the UI Automation tree and are not checked here (they are covered by the
  key checks in LocalizationTests).
#>
param([string]$Out = (Join-Path $env:TEMP 'vdm-ui-l10n'))
$root = Split-Path -Parent $PSScriptRoot
Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
$env:VDM_DATA_DIR = Join-Path $Out 'data'
$env:VDM_PIPE_NAME = 'vdm-ui-l10n-' + [guid]::NewGuid().ToString('N')
$env:VDM_CORE_PATH = Join-Path $root 'target\debug\vdmcore.exe'
$env:VDM_NO_TRAY = '1'
$env:VDM_LANGUAGE = 'qps-ploc'
$env:VDM_UI_SNAPSHOT_DIR = Join-Path $Out 'snaps'
New-Item -ItemType Directory -Force $env:VDM_DATA_DIR | Out-Null
# All toolbar buttons (the grabber button is hidden by default).
Set-Content -Encoding ascii (Join-Path $env:VDM_DATA_DIR 'ui.json') '{"Layout": 2, "HiddenButtons": []}'
$app = Start-Process (Join-Path $root 'ui\Velocity.App\bin\Debug\net10.0-windows\Velocity.exe') -PassThru
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
$PC = [System.Windows.Automation.PropertyCondition]
$CT = [System.Windows.Automation.ControlType]
$walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
# End of every pseudo-translated string (middle dot + bracket); written as a
# code so the script's own encoding does not matter.
$marker = [string][char]0xB7 + ']'
$problems = New-Object System.Collections.Generic.List[string]
$script:checked = 0

# Not Velocity's text: the Windows window frame, and day and month names that
# come from the Windows regional format.
# Browser and video format names are the same in every language.
$allowed = '^(Minimize|Maximize|Restore|Close|System|Google Chrome, Opera, Vivaldi|Microsoft Edge|Mozilla Firefox|Brave|Chromium|MP4|MKV|WEBM|TS)$'
$days = [System.Globalization.CultureInfo]::CurrentCulture.DateTimeFormat
$regional = @($days.AbbreviatedDayNames + $days.DayNames + $days.MonthNames + $days.AbbreviatedMonthNames | Where-Object { $_ })

function Windows-Of-App {
    # Dialogs owned by the main window are its children in the automation tree.
    foreach ($top in $AE::RootElement.FindAll($TS::Children, (New-Object $PC($AE::ProcessIdProperty, $app.Id)))) {
        $top
        $top.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, $CT::Window)))
    }
}
function Wait-Window($exclude, $timeout = 15) {
    $deadline = (Get-Date).AddSeconds($timeout)
    while ((Get-Date) -lt $deadline) {
        foreach ($w in Windows-Of-App) {
            $h = $w.Current.NativeWindowHandle
            if ($exclude -notcontains $h) { return $w }
        }
        Start-Sleep -Milliseconds 200
    }
    throw 'window did not open'
}
function Invoke-Id($r, $id) {
    # Controls of a window that just opened may appear a moment later.
    for ($i = 0; $i -lt 25; $i++) {
        $e = $r.FindFirst($TS::Descendants, (New-Object $PC($AE::AutomationIdProperty, $id)))
        if ($e) { break }
        Start-Sleep -Milliseconds 200
    }
    if (-not $e) { throw "element id '$id' not found" }
    $e.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Check($w, $where) {
    $all = $w.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    $items = @($w) + @($all)
    foreach ($e in $items) {
        $c = $e.Current
        if ($c.IsOffscreen -and $c.ControlType -ne $CT::TabItem) { continue }
        $parent = $walker.GetParent($e)
        if ($parent -and $parent.Current.ControlType -eq $CT::ScrollBar) { continue }
        # Grid rows and cells show stored data (category names, folders,
        # extensions), not interface text.
        if ($c.ControlType -in @($CT::DataItem, $CT::Custom)) { continue }
        if ($parent -and $parent.Current.ControlType -in @($CT::DataItem, $CT::Custom)) { continue }
        $text = $c.Name.Trim()
        if ($text -notmatch '\p{L}{2}') { continue }
        $script:checked++
        if ($text.Contains($marker)) { continue }
        if ($text -match $allowed -or $regional -contains $text) { continue }
        $kind = $c.ControlType.ProgrammaticName -replace 'ControlType\.', ''
        $problems.Add("${where}: $kind '$text' ($($c.AutomationId))")
    }
}
function Check-Tabs($w, $where) {
    Check $w $where
    foreach ($t in $w.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, $CT::TabItem)))) {
        $t.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        Start-Sleep -Milliseconds 400
        Check $w "$where / $($t.Current.Name)"
    }
}
function Close-Win($w) {
    $w.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Start-Sleep -Milliseconds 500
}

try {
    $main = Wait-Window @()
    Start-Sleep -Seconds 3
    $mainHandle = $main.Current.NativeWindowHandle
    Check $main 'Main window'
    # Add URL: the address first, then one file or several.
    foreach ($add in @(@('http://127.0.0.1:9/a.zip', 'Download File Info'), @('http://127.0.0.1:9/a.zip http://127.0.0.1:9/b.zip', 'Add download'))) {
        Invoke-Id $main 'ToolAddUrl'
        $w = Wait-Window @($mainHandle)
        Start-Sleep -Milliseconds 500
        Check $w 'New address'
        $h = $w.Current.NativeWindowHandle
        $w.FindFirst($TS::Descendants, (New-Object $PC($AE::AutomationIdProperty, 'AddressBox'))).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($add[0])
        Invoke-Id $w 'OkButton'
        $w = Wait-Window @($mainHandle, $h)
        Start-Sleep -Milliseconds 800
        Check $w $add[1]
        Close-Win $w
    }
    foreach ($pair in @(@('ToolOptions', 'Options'), @('ToolGrabber', 'Site grabber'), @('ToolManageQueues', 'Scheduler'))) {
        Invoke-Id $main $pair[0]
        $w = Wait-Window @($mainHandle)
        Start-Sleep -Milliseconds 800
        if ($pair[1] -eq 'Options') {
            Invoke-Id $w 'MoreButton' # Velocity's own options, a second window
            $m = Wait-Window @($mainHandle, $w.Current.NativeWindowHandle)
            Check-Tabs $m 'More options'
            Close-Win $m
        }
        Check-Tabs $w $pair[1]
        Close-Win $w
    }
} finally {
    $children = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($app.Id)" -ErrorAction SilentlyContinue
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    foreach ($c in $children) { Stop-Process -Id $c.ProcessId -Force -ErrorAction SilentlyContinue }
}

if ($problems.Count) {
    $problems | Sort-Object -Unique | ForEach-Object { Write-Host $_ -ForegroundColor Red }
    Write-Host "ui-l10n: $(($problems | Sort-Object -Unique).Count) untranslated text(s) among $script:checked checked" -ForegroundColor Red
    exit 1
}
Write-Host "ui-l10n: $script:checked texts checked, all translated." -ForegroundColor Green
