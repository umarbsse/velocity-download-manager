<#
.SYNOPSIS
  Runs every automated test suite: Rust workspace, .NET solution, browser extension.
  Exits non-zero if any suite fails.
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\Program Files\dotnet;$env:PATH"
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:DOTNET_NOLOGO = '1'
$failed = @()

function Invoke-Suite([string]$name, [string]$dir, [scriptblock]$cmd) {
    Write-Host "=== $name ===" -ForegroundColor Cyan
    Push-Location $dir
    try {
        & $cmd
        if ($LASTEXITCODE -ne 0) { $script:failed += $name }
    } finally { Pop-Location }
}

Invoke-Suite 'policy: source' $root { powershell -NoProfile -ExecutionPolicy Bypass -File "$root\scripts\check-source.ps1" }
Invoke-Suite 'rust: fmt'    $root { cargo fmt --all -- --check }
Invoke-Suite 'rust: clippy' $root { cargo clippy --workspace --all-targets -- -D warnings }
Invoke-Suite 'rust: test'   $root { cargo test --workspace }
Invoke-Suite 'dotnet: test' "$root\ui" { dotnet test Velocity.slnx }
Invoke-Suite 'extension: install'   "$root\extension" { npm ci --no-fund --no-audit }
Invoke-Suite 'extension: typecheck' "$root\extension" { npm run typecheck }
Invoke-Suite 'extension: test'      "$root\extension" { npm test }

if ($failed.Count) {
    Write-Host "FAILED: $($failed -join ', ')" -ForegroundColor Red
    exit 1
}
Write-Host 'All suites passed.' -ForegroundColor Green
