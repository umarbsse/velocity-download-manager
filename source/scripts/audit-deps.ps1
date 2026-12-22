<#
.SYNOPSIS
  Dependency vulnerability scan (FEATURE_MATRIX S9). Needs network access to
  read the public advisory databases; run before each release.
  - Rust:  cargo audit (RustSec advisory database)
  - .NET:  dotnet list package --vulnerable --include-transitive (NuGet / GitHub advisories)
  - npm:   npm audit (extension build tooling; the shipped extension has no runtime dependencies)
  Installs cargo-audit if missing. Exits non-zero if any scanner reports a vulnerability.
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\Program Files\dotnet;$env:PATH"
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:DOTNET_NOLOGO = '1'
$failed = @()

Write-Host '=== cargo audit ===' -ForegroundColor Cyan
if (-not (Get-Command cargo-audit -ErrorAction SilentlyContinue)) { cargo install cargo-audit --locked }
Push-Location $root
try {
    cargo audit --deny warnings
    if ($LASTEXITCODE -ne 0) { $failed += 'cargo audit' }
} finally { Pop-Location }

Write-Host '=== dotnet list package --vulnerable ===' -ForegroundColor Cyan
Push-Location "$root\ui"
try {
    $out = dotnet list Velocity.slnx package --vulnerable --include-transitive 2>&1 | Out-String
    Write-Host $out
    if ($LASTEXITCODE -ne 0 -or $out -match '(?i)has the following vulnerable packages') { $failed += 'dotnet vulnerable packages' }
} finally { Pop-Location }

Write-Host '=== npm audit ===' -ForegroundColor Cyan
Push-Location "$root\extension"
try {
    npm audit --audit-level=low
    if ($LASTEXITCODE -ne 0) { $failed += 'npm audit' }
} finally { Pop-Location }

if ($failed.Count) {
    Write-Host "Vulnerabilities or scan errors: $($failed -join ', ')" -ForegroundColor Red
    exit 1
}
Write-Host 'No known vulnerabilities.' -ForegroundColor Green
