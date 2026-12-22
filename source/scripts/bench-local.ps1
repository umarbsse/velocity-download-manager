<#
.SYNOPSIS
  Benchmarks vdm.exe (release) against the local vdm-testserver.
  Prints a Markdown table: wall time, throughput, CPU time, peak memory.
  Every downloaded file is verified against the server's deterministic content
  by SHA-256 (computed by vdm --checksum).
.NOTES
  Requires: cargo build --release -p vdm-cli -p vdm-testserver
  Loopback results measure engine overhead, not internet speed.
#>
param(
    [int]$Port = 8787,
    [string]$Out = (Join-Path $env:TEMP 'vdm-bench')
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$vdm = Join-Path $root 'target\release\vdm.exe'
$srv = Join-Path $root 'target\release\vdm-testserver.exe'
foreach ($f in $vdm, $srv) { if (-not (Test-Path $f)) { throw "missing $f; build release first" } }

New-Item -ItemType Directory -Force $Out | Out-Null
$db = Join-Path $Out 'bench.db'
Remove-Item $db, "$db-wal", "$db-shm" -ErrorAction SilentlyContinue
$server = Start-Process $srv -ArgumentList "--addr 127.0.0.1:$Port" -PassThru -WindowStyle Hidden
Start-Sleep -Milliseconds 500

# Expected SHA-256 of the server's content, computed by streaming it once with curl.
function Get-ExpectedHash([string]$path) {
    $tmp = Join-Path $Out 'ref.bin'
    & curl.exe -s -o $tmp "http://127.0.0.1:$Port$path"
    $h = (Get-FileHash $tmp -Algorithm SHA256).Hash.ToLower()
    Remove-Item $tmp
    return $h
}

$scenarios = @(
    @{ Name = '1 GiB, unthrottled, 1 conn';   Path = '/file/1073741824?seed=1'; Conns = 1 },
    @{ Name = '1 GiB, unthrottled, 8 conns';  Path = '/file/1073741824?seed=1'; Conns = 8 },
    @{ Name = '1 GiB, unthrottled, 16 conns'; Path = '/file/1073741824?seed=1'; Conns = 16 },
    @{ Name = '100 MB, 2 MB/s per conn, 1 conn';   Path = '/file/100000000?seed=2&rate=2000000'; Conns = 1 },
    @{ Name = '100 MB, 2 MB/s per conn, 8 conns';  Path = '/file/100000000?seed=2&rate=2000000'; Conns = 8 },
    @{ Name = '100 MB, 2 MB/s per conn, 16 conns'; Path = '/file/100000000?seed=2&rate=2000000'; Conns = 16 },
    @{ Name = '200 MB, first 3 conns dropped at 5 MB, 8 conns'; Path = '/file/200000000?seed=3&drop=5000000&dropfirst=3'; Conns = 8 },
    @{ Name = '200 MB, no range support (single stream)'; Path = '/file/200000000?seed=4&norange=1'; Conns = 8 }
)

$hashes = @{}
$rows = @()
try {
    foreach ($s in $scenarios) {
        $hashKey = ($s.Path -replace '&(rate|drop|dropfirst|norange)=[^&]*', '')
        if (-not $hashes.ContainsKey($hashKey)) { $hashes[$hashKey] = Get-ExpectedHash $hashKey }
        $dest = Join-Path $Out 'files'
        Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue
        $args = @('--db', "`"$db`"", '--quiet', 'get', "`"http://127.0.0.1:$Port$($s.Path)`"",
                  '-c', $s.Conns, '-o', "`"$dest`"", '--checksum', "sha256:$($hashes[$hashKey])")
        $sw = [Diagnostics.Stopwatch]::StartNew()
        $p = Start-Process $vdm -ArgumentList $args -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $Out 'stdout.txt')
        $null = $p.Handle  # keep the handle so ExitCode is available after exit
        $peak = 0; $cpu = [TimeSpan]::Zero
        while (-not $p.HasExited) {
            try { $p.Refresh(); $peak = [Math]::Max($peak, $p.PeakWorkingSet64); $cpu = $p.TotalProcessorTime } catch {}
            Start-Sleep -Milliseconds 50
        }
        $p.WaitForExit()
        $sw.Stop()
        $file = Get-ChildItem $dest -File | Select-Object -First 1
        $ok = ($p.ExitCode -eq 0) -and $file
        $bytes = if ($file) { $file.Length } else { 0 }
        $secs = $sw.Elapsed.TotalSeconds
        $rows += [pscustomobject]@{
            Scenario     = $s.Name
            Result       = $(if ($ok) { 'OK, SHA-256 verified' } else { "FAILED (exit $($p.ExitCode))" })
            'Time (s)'   = '{0:N2}' -f $secs
            'MB/s'       = '{0:N0}' -f ($bytes / 1MB / $secs)
            'CPU (s)'    = '{0:N2}' -f $cpu.TotalSeconds
            'Peak RAM (MB)' = '{0:N1}' -f ($peak / 1MB)
        }
    }
} finally {
    Stop-Process -Id $server.Id -ErrorAction SilentlyContinue
    Remove-Item (Join-Path $Out 'files') -Recurse -Force -ErrorAction SilentlyContinue
}

"| Scenario | Result | Time (s) | MB/s | CPU (s) | Peak RAM (MB) |"
"|---|---|---:|---:|---:|---:|"
foreach ($r in $rows) { "| $($r.Scenario) | $($r.Result) | $($r.'Time (s)') | $($r.'MB/s') | $($r.'CPU (s)') | $($r.'Peak RAM (MB)') |" }
