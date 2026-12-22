<#
.SYNOPSIS
  Measures Velocity with a large history (10,000 downloads, 8 segments each):
  - store: insert, list, duplicate check (vdm-store scale test)
  - vdmcore: start-up time, idle CPU and memory over 30 s
  - Velocity: time until the main window lists the downloads, memory
  Uses release builds and an isolated data folder; results go to the console
  and are recorded by hand in docs/PERFORMANCE.md.
#>
param([string]$Out = (Join-Path $env:TEMP 'vdm-bench-scale'), [int]$IdleSeconds = 30)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\Program Files\dotnet;$env:PATH"
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
$data = Join-Path $Out 'data'
New-Item -ItemType Directory -Force $data | Out-Null

Push-Location $root
try {
    cargo build --release -p vdm-core --bin vdmcore
    if ($LASTEXITCODE) { throw 'cargo build failed' }
    dotnet build ui/Velocity.App -c Release -v q
    if ($LASTEXITCODE) { throw 'dotnet build failed' }
    Write-Host '=== store: 10,000 downloads ===' -ForegroundColor Cyan
    $env:VDM_SCALE_DB = Join-Path $data 'velocity.db'
    $ErrorActionPreference = 'Continue'
    cargo test -q -p vdm-store --release --test scale -- --ignored --nocapture | Select-String 'insert 10k|test result'
    $ErrorActionPreference = 'Stop'
    Remove-Item Env:VDM_SCALE_DB
} finally { Pop-Location }

$env:VDM_DATA_DIR = $data
$env:VDM_PIPE_NAME = 'vdm-bench-' + [guid]::NewGuid().ToString('N')
$env:VDM_NO_TRAY = '1'
$core = Join-Path $root 'target\release\vdmcore.exe'
$env:VDM_CORE_PATH = $core
$token = Join-Path $data 'ipc.token'

Write-Host '=== vdmcore ===' -ForegroundColor Cyan
$sw = [Diagnostics.Stopwatch]::StartNew()
$p = Start-Process $core -PassThru -WindowStyle Hidden
while (-not (Test-Path $token)) { Start-Sleep -Milliseconds 20; if ($sw.Elapsed.TotalSeconds -gt 60) { throw 'vdmcore did not start' } }
Write-Host ("start-up (pipe ready): {0:N0} ms" -f $sw.Elapsed.TotalMilliseconds)
Start-Sleep -Seconds 2
$p.Refresh(); $cpu0 = $p.TotalProcessorTime
Start-Sleep -Seconds $IdleSeconds
$p.Refresh()
$idle = ($p.TotalProcessorTime - $cpu0).TotalMilliseconds
Write-Host ("idle {0} s: CPU {1:N0} ms ({2:N3} %), working set {3:N1} MB, private {4:N1} MB" -f $IdleSeconds, $idle, ($idle / ($IdleSeconds * 10)), ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB))

Write-Host '=== Velocity ===' -ForegroundColor Cyan
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$AE = [System.Windows.Automation.AutomationElement]
$TS = [System.Windows.Automation.TreeScope]
$PC = [System.Windows.Automation.PropertyCondition]
$ui = Join-Path $root 'ui\Velocity.App\bin\Release\net10.0-windows\Velocity.exe'
$sw = [Diagnostics.Stopwatch]::StartNew()
$app = Start-Process $ui -PassThru
$status = $null
while ($sw.Elapsed.TotalSeconds -lt 120) {
    # The status bar reports the number of downloads once the list is loaded.
    $w = $AE::RootElement.FindFirst($TS::Children, (New-Object $PC($AE::ProcessIdProperty, $app.Id)))
    if ($w) {
        $t = $w.FindAll($TS::Descendants, (New-Object $PC($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text))) |
            Where-Object { $_.Current.Name -match '10[,.]?000' } | Select-Object -First 1
        if ($t) { $status = $t.Current.Name; break }
    }
    Start-Sleep -Milliseconds 100
}
if (-not $status) { Write-Host 'the list did not show 10,000 downloads' -ForegroundColor Red }
else { Write-Host ("window with 10,000 downloads listed: {0:N0} ms ({1})" -f $sw.Elapsed.TotalMilliseconds, $status) }
# Let the UI Automation queries above settle (they make the window do work).
Start-Sleep -Seconds 10
$app.Refresh(); $c0 = $app.TotalProcessorTime
Write-Host ("Velocity CPU to start and list: {0:N0} ms (includes answering this script's UI Automation queries)" -f $c0.TotalMilliseconds)
Start-Sleep -Seconds 10
$app.Refresh()
Write-Host ("Velocity idle 10 s: CPU {0:N0} ms, working set {1:N1} MB, private {2:N1} MB" -f ($app.TotalProcessorTime - $c0).TotalMilliseconds, ($app.WorkingSet64 / 1MB), ($app.PrivateMemorySize64 / 1MB))
$p.Refresh()
Write-Host ("vdmcore with the window attached: working set {0:N1} MB" -f ($p.WorkingSet64 / 1MB))

Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
