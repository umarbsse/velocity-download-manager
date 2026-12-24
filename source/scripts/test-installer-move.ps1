<#
.SYNOPSIS
  Checks that the installer replaces a per-user installation of an older
  version: old copy removed, sign-in choice kept, new copy in place. Uses small
  stand-in programs and its own ids, so an installed Velocity is not touched.
  (Administrator rights are not needed: the test build moves in per-user mode.)
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
$iss = (Get-ChildItem "$root\installer\*.iss" | Select-Object -First 1).FullName
$work = Join-Path $env:TEMP ('vdm-move-' + [guid]::NewGuid().ToString('N'))
$stage = "$work\stage"; $old = "$work\old"; $new = "$work\new"
$idA = '{' + [guid]::NewGuid().ToString().ToUpper() + '}'; $idB = '{' + [guid]::NewGuid().ToString().ToUpper() + '}'
$runName = 'VelocityDM-move-test'; $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
function Key($id) { "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\${id}_is1" }
function Check($ok, $what) { if (-not $ok) { throw "FAILED: $what" }; "ok: $what" }
function Go($file, $argList) { $p = Start-Process $file -ArgumentList $argList -PassThru; $p.WaitForExit(); $p.ExitCode }
New-Item -ItemType Directory -Force "$stage\browser-extension" | Out-Null
# Stand-ins that do nothing (no vdmcore.exe: nothing is asked to stop).
foreach ($n in 'Velocity.exe', 'vdm-nmhost.exe') { Copy-Item "$env:WINDIR\System32\whoami.exe" "$stage\$n" }
try {
    $common = '/Q', "/DStage=$stage", "/DOutDir=$work", "/DRunName=$runName", "/DLinkScheme=$runName", "/DAppName=$runName"
    & $iscc @common /DAppVersion=0.6.2 "/DAppGuid=$idA" /DSetupName=old $iss; Check ($LASTEXITCODE -eq 0) 'old test installer compiled'
    & $iscc @common /DAppVersion=0.6.3 "/DAppGuid=$idB" "/DOldGuid=$idA" /DTestMove /DSetupName=new $iss; Check ($LASTEXITCODE -eq 0) 'new test installer compiled'
    $silent = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER'
    Check ((Go "$work\old.exe" ($silent + "/DIR=`"$old`"" + '/TASKS="startup"')) -eq 0) 'older version installed'
    Check ((Test-Path "$old\Velocity.exe") -and (Test-Path (Key $idA))) 'older version registered'
    Check ((Go "$work\new.exe" ($silent + "/DIR=`"$new`"" + '/TASKS=""' + "/LOG=`"$work\new.log`"")) -eq 0) 'new version installed'
    Check (-not (Test-Path "$old\Velocity.exe")) 'old program files removed'
    Check (-not (Test-Path (Key $idA))) 'old uninstall entry removed'
    Check ((Test-Path "$new\Velocity.exe") -and (Test-Path (Key $idB))) 'new version in place'
    Check ((Get-ItemProperty $runKey).$runName -eq "`"$new\vdmcore.exe`" --background") 'sign-in choice kept, pointing at the new folder'
    'PASS: the older per-user installation is replaced.'
} finally {
    foreach ($d in $old, $new) { if (Test-Path "$d\unins000.exe") { $null = Go "$d\unins000.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') } }
    Start-Sleep -Seconds 2
    Remove-ItemProperty $runKey $runName -ErrorAction SilentlyContinue
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
