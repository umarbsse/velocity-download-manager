<#
.SYNOPSIS
  Runtime check that Velocity makes no network connections on its own
  (FEATURE_MATRIX S10): starts an isolated vdmcore and Velocity with default
  settings, leaves them idle, and samples every TCP connection and UDP socket
  owned by either process four times a second. Anything other than the local
  machine fails the check.
.NOTES
  Sampling can miss a connection shorter than 250 ms, and DNS lookups are made
  by the Windows DNS Client service on the program's behalf, so they are not
  attributed to it. scripts/check-source.ps1 covers the source side (no
  built-in addresses). Requires debug builds.
#>
param([int]$Seconds = 60, [string]$Out = (Join-Path $env:TEMP 'vdm-network-audit'))
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
$env:VDM_DATA_DIR = Join-Path $Out 'data'
$env:VDM_PIPE_NAME = 'vdm-net-audit-' + [guid]::NewGuid().ToString('N')
$env:VDM_CORE_PATH = Join-Path $root 'target\debug\vdmcore.exe'
$env:VDM_NO_TRAY = '1'
$app = Start-Process (Join-Path $root 'ui\Velocity.App\bin\Debug\net10.0-windows\Velocity.exe') -PassThru
$seen = @{}
$core = $null
try {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $deadline) {
        if (-not $core) {
            $core = Get-CimInstance Win32_Process -Filter "ParentProcessId=$($app.Id)" | Where-Object Name -eq 'vdmcore.exe' | Select-Object -First 1
        }
        $pids = @($app.Id) + @($core | ForEach-Object ProcessId)
        foreach ($c in Get-NetTCPConnection -ErrorAction SilentlyContinue | Where-Object { $pids -contains $_.OwningProcess }) {
            $remote = "$($c.RemoteAddress):$($c.RemotePort)"
            if ($c.RemoteAddress -notin @('0.0.0.0', '::', '127.0.0.1', '::1')) { $seen["tcp $remote ($($c.State))"] = $c.OwningProcess }
        }
        foreach ($u in Get-NetUDPEndpoint -ErrorAction SilentlyContinue | Where-Object { $pids -contains $_.OwningProcess }) {
            if ($u.LocalAddress -notin @('127.0.0.1', '::1')) { $seen["udp socket $($u.LocalAddress):$($u.LocalPort)"] = $u.OwningProcess }
        }
        Start-Sleep -Milliseconds 250
    }
} finally {
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    if ($core) { Stop-Process -Id $core.ProcessId -Force -ErrorAction SilentlyContinue }
}
if (-not $core) { Write-Host 'vdmcore was not started by Velocity' -ForegroundColor Red; exit 1 }
if ($seen.Count) {
    $seen.GetEnumerator() | ForEach-Object { Write-Host "$($_.Key) by process $($_.Value)" -ForegroundColor Red }
    exit 1
}
Write-Host "network-audit: no connections or sockets other than this computer in $Seconds s (Velocity $($app.Id), vdmcore $($core.ProcessId))." -ForegroundColor Green
