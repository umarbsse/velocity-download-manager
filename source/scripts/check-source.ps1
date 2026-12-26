<#
.SYNOPSIS
  Static policy checks on the product source (run by test-all.ps1):
  1. Programs are never started through a shell (cmd, PowerShell): only
     argument vectors (FEATURE_MATRIX S5).
  2. No hard-coded network addresses other than test/example hosts: the
     product has no built-in servers (no telemetry, no hidden connections;
     FEATURE_MATRIX S10). The one exception is the project's own GitHub
     release, where vdmcore looks for updates when the user asks for it.
  3. No analytics/telemetry/crash-reporting packages in any lock file.
  Exits non-zero and lists the offending lines on failure.
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$problems = New-Object System.Collections.Generic.List[string]

$sources = @(
    Get-ChildItem -Recurse -File -Path "$root\core\crates" -Include *.rs
    Get-ChildItem -Recurse -File -Path "$root\ui\Velocity.App", "$root\ui\Velocity.Core" -Include *.cs, *.xaml |
        Where-Object { $_.FullName -notmatch '\\(obj|bin)\\' }
    Get-ChildItem -Recurse -File -Path "$root\extension\src" -Include *.ts, *.json, *.html
)

# 1. Shell launches.
$shellPattern = '(Command::new|ProcessStartInfo|Process\.Start)\s*\(\s*(@?"|r#?")?\s*(cmd|cmd\.exe|powershell|powershell\.exe|pwsh|pwsh\.exe|wscript|cscript|mshta)\b'
foreach ($f in $sources) {
    $n = 0
    foreach ($line in [IO.File]::ReadAllLines($f.FullName)) {
        $n++
        if ($line -match $shellPattern -or $line -match "cmd /c") {
            $problems.Add("shell launch: $($f.FullName):$n  $($line.Trim())")
        }
    }
}

# 2. Network addresses: only reserved test/example hosts and XML namespaces.
$allowed = '^(localhost|127\.0\.0\.1|\[::1\]|10\.0\.0\.1|[^.]+|.*\.test|.*\.example|.*\.invalid|example\.(com|org|net)|.*\.example\.(com|org|net)|schemas\.microsoft\.com|schemas\.openxmlformats\.org|www\.w3\.org|ns\.adobe\.com|aka\.ms)$'
foreach ($f in $sources) {
    $n = 0
    foreach ($line in [IO.File]::ReadAllLines($f.FullName)) {
        $n++
        foreach ($m in [regex]::Matches($line, '(?i)\b(?:https?|ftps?|wss?)://([A-Za-z0-9._-]+)')) {
            $host_ = $m.Groups[1].Value.ToLowerInvariant().TrimEnd('.')
            # The one address of the project's own: signed update information, read only when the user allows it.
            if ($f.Name -eq 'update.rs' -and $line.Trim() -eq '"https://github.com/umarbsse/velocity-download-manager/releases/latest/download/update.json";') { continue }
            if ($host_ -and $host_ -notmatch $allowed) {
                $problems.Add("network address: $($f.FullName):$n  $host_")
            }
        }
    }
}

# 3. Telemetry packages.
$telemetry = '(?i)\b(sentry|applicationinsights|app-insights|mixpanel|segment-analytics|analytics-node|google-analytics|@google-analytics|amplitude|bugsnag|datadog|newrelic|posthog|appcenter|opentelemetry-otlp|rollbar|honeybadger)\b'
foreach ($lock in @("$root\Cargo.lock", "$root\extension\package-lock.json") + @(Get-ChildItem -Recurse -File -Path "$root\ui" -Filter *.csproj | ForEach-Object FullName)) {
    if (-not (Test-Path $lock)) { continue }
    $n = 0
    foreach ($line in [IO.File]::ReadAllLines($lock)) {
        $n++
        if ($line -match $telemetry) { $problems.Add("telemetry package: ${lock}:$n  $($line.Trim())") }
    }
}

if ($problems.Count) {
    $problems | ForEach-Object { Write-Host $_ -ForegroundColor Red }
    Write-Host "check-source: $($problems.Count) problem(s)" -ForegroundColor Red
    exit 1
}
Write-Host "check-source: $($sources.Count) files checked, no problems." -ForegroundColor Green
exit 0
