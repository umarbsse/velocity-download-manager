<#
.SYNOPSIS
  Accessibility audit through Windows UI Automation (what screen readers use).
  Opens an isolated Velocity, then the main window, Add download, Options,
  Site grabber and Queues windows; selects every tab; and checks every
  interactive control (buttons, text boxes, lists, check boxes, combo boxes,
  tabs, grids, menu items):
  - it has an accessible name (its own, or a label pointing at it), and the
    name is not a .NET type name;
  - it can be reached with the keyboard (focusable) unless it is disabled.
  Exits non-zero and lists the controls that fail.
.NOTES
  Requires debug builds (cargo build --workspace; dotnet build ui/Velocity.App).
#>
param([string]$Out = (Join-Path $env:TEMP 'vdm-ui-a11y'))
$root = Split-Path -Parent $PSScriptRoot
Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
$env:VDM_DATA_DIR = Join-Path $Out 'data'
$env:VDM_PIPE_NAME = 'vdm-ui-a11y-' + [guid]::NewGuid().ToString('N')
$env:VDM_CORE_PATH = Join-Path $root 'target\debug\vdmcore.exe'
$env:VDM_NO_TRAY = '1'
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
$problems = New-Object System.Collections.Generic.List[string]
$checked = 0

function Find-Window($title, $timeout = 15) {
    $deadline = (Get-Date).AddSeconds($timeout)
    $cond = New-Object System.Windows.Automation.AndCondition((New-Object $PC($AE::ProcessIdProperty, $app.Id)), (New-Object $PC($AE::ControlTypeProperty, $CT::Window)))
    while ((Get-Date) -lt $deadline) {
        foreach ($top in $AE::RootElement.FindAll($TS::Children, $cond)) {
            if ($top.Current.Name -like $title) { return $top }
            foreach ($w in $top.FindAll($TS::Descendants, $cond)) { if ($w.Current.Name -like $title) { return $w } }
        }
        Start-Sleep -Milliseconds 200
    }
    throw "window '$title' not found"
}
function Find($r, $name) {
    $cond = New-Object System.Windows.Automation.AndCondition((New-Object $PC($AE::NameProperty, $name)), (New-Object $PC($AE::ControlTypeProperty, $CT::Button)))
    $e = $r.FindFirst($TS::Descendants, $cond)
    if (-not $e) { throw "button '$name' not found" }
    $e
}
function FindId($r, $id) {
    $e = $r.FindFirst($TS::Descendants, (New-Object $PC($AE::AutomationIdProperty, $id)))
    if (-not $e) { throw "element id '$id' not found" }
    $e
}
function Enter-Address($url) {
    Invoke-El (FindId $main 'ToolAddUrl')
    $a = Find-Window 'Enter new address to download'
    Audit $a 'New address'
    (FindId $a 'AddressBox').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($url)
    Invoke-El (FindId $a 'OkButton')
}
function Invoke-El($e) { $e.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }

$interactive = @($CT::Button, $CT::Edit, $CT::ComboBox, $CT::CheckBox, $CT::RadioButton, $CT::List,
    $CT::DataGrid, $CT::Tree, $CT::TabItem, $CT::MenuItem, $CT::Slider, $CT::Spinner, $CT::Hyperlink,
    $CT::ListItem, $CT::DataItem, $CT::TreeItem, $CT::SplitButton)

$walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
function Audit($w, $where) {
    $all = $w.FindAll($TS::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($e in $all) {
        $c = $e.Current
        if ($interactive -notcontains $c.ControlType) { continue }
        if ($c.IsOffscreen -and $c.ControlType -ne $CT::TabItem) { continue }
        # Parts of standard WPF controls that are operated through their owner
        # (scroll bars by the scrolled content, tree expanders by the tree item).
        $parent = $walker.GetParent($e)
        if ($parent -and $parent.Current.ControlType -in @($CT::ScrollBar)) { continue }
        if ($c.AutomationId -eq 'Expander' -and $parent -and $parent.Current.ControlType -eq $CT::TreeItem) { continue }
        $script:checked++
        $id = if ($c.AutomationId) { $c.AutomationId } else { $c.ClassName }
        $kind = $c.ControlType.ProgrammaticName -replace 'ControlType\.', ''
        $labelled = $null -ne $c.LabeledBy -and $c.LabeledBy.Current.Name
        if (-not $c.Name.Trim() -and -not $labelled) {
            $problems.Add("${where}: $kind '$id' has no accessible name")
        } elseif ($c.Name -match '^(Velocity|System|MS)\.[A-Za-z0-9_.+`]+$') {
            $problems.Add("${where}: $kind '$id' is announced as the type name '$($c.Name)'")
        }
        $needsFocus = $c.ControlType -in @($CT::Button, $CT::Edit, $CT::ComboBox, $CT::CheckBox, $CT::RadioButton, $CT::Slider, $CT::Hyperlink)
        if ($needsFocus -and $c.IsEnabled -and -not $c.IsKeyboardFocusable) {
            $problems.Add("${where}: $kind '$($c.Name)' ($id, parent $($parent.Current.ControlType.ProgrammaticName) '$($parent.Current.ClassName)') cannot be reached with the keyboard")
        }
    }
}

function Audit-Tabs($w, $where) {
    Audit $w $where
    $tabs = $w.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, $CT::TabItem)))
    foreach ($t in $tabs) {
        $t.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        Start-Sleep -Milliseconds 400
        Audit $w "$where / $($t.Current.Name -replace '_', '')"
    }
}

function Close-Dialog($w) {
    $cancel = $w.FindFirst($TS::Descendants, (New-Object $PC($AE::NameProperty, 'Cancel')))
    if ($cancel) { Invoke-El $cancel }
    else { $w.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close() }
    Start-Sleep -Milliseconds 500
}

try {
    $main = Find-Window 'Velocity Download Manager*'
    Start-Sleep -Seconds 2
    Audit $main 'Main window'

    Enter-Address 'http://127.0.0.1:9/a.zip'
    $w = Find-Window 'Download File Info'
    Audit $w 'Download File Info'
    Close-Dialog $w
    Enter-Address 'http://127.0.0.1:9/a.zip http://127.0.0.1:9/b.zip'
    $w = Find-Window 'Add download'
    Audit $w 'Add download'
    Close-Dialog $w

    Invoke-El (Find $main 'Options')
    $w = Find-Window 'Options'
    Audit-Tabs $w 'Options'
    foreach ($t in $w.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, $CT::TabItem)))) { if ($t.Current.Name -eq 'General') { $t.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select() } }
    Start-Sleep -Milliseconds 400
    Invoke-El (FindId $w 'MoreButton')
    $m = Find-Window 'More Velocity options'
    Audit-Tabs $m 'More options'
    Close-Dialog $m
    Close-Dialog $w

    Invoke-El (FindId $main 'ToolGrabber')
    $w = Find-Window 'Site grabber'
    Audit-Tabs $w 'Site grabber'
    $w.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    Start-Sleep -Milliseconds 500

    Invoke-El (FindId $main 'ToolManageQueues')
    $w = Find-Window 'Scheduler'
    Audit-Tabs $w 'Scheduler'
    $w.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
} finally {
    # Stop only what this script started: Velocity and the vdmcore it launched.
    $children = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($app.Id)" -ErrorAction SilentlyContinue
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    foreach ($c in $children) { Stop-Process -Id $c.ProcessId -Force -ErrorAction SilentlyContinue }
}

if ($problems.Count) {
    $problems | Sort-Object -Unique | ForEach-Object { Write-Host $_ -ForegroundColor Red }
    Write-Host "ui-a11y: $($problems.Count) problem(s) in $checked controls" -ForegroundColor Red
    exit 1
}
Write-Host "ui-a11y: $checked controls checked, no problems." -ForegroundColor Green
