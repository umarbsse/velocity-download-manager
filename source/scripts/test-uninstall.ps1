<#
.SYNOPSIS
  Checks installing over a running Velocity, and the uninstaller, without building the release installer: the entry
  Windows shows under Programs and Features, the Start menu shortcut, and that
  uninstalling while Velocity is open leaves nothing behind. Uses the debug
  vdmcore.exe, stand-ins for the other programs, and its own name, ids, pipe
  and data folder, so an installed Velocity is not touched.
  Needs `cargo build --workspace` and Inno Setup 6; no administrator rights.
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 is not installed.' }
$name = 'VelocityDM-uninstall-test'
$work = Join-Path $env:TEMP ('vdm-uninst-' + [guid]::NewGuid().ToString('N'))
$stage = "$work\stage"; $app = "$work\app"; $other = "$work\other"
$id = '{' + [guid]::NewGuid().ToString().ToUpper() + '}'
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\${id}_is1"
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$menu = [Environment]::GetFolderPath('Programs')
$realData = Join-Path $env:LOCALAPPDATA 'Velocity'; $dataExisted = Test-Path $realData
$started = @()
function Check($ok, $what) { if (-not $ok) { throw "FAILED: $what" }; "ok: $what" }
function Go($file, $argList) { $p = Start-Process $file -ArgumentList $argList -PassThru; $null = $p.Handle; $p.WaitForExit(); $p.ExitCode }
$saved = $env:VDM_DATA_DIR, $env:VDM_PIPE_NAME, $env:VDM_NO_TRAY
try {
    New-Item -ItemType Directory -Force "$stage\nodejs", "$stage\browser-extension", $other | Out-Null
    # ping.exe stands in for programs that keep running (and ends at once when given --unregister).
    foreach ($f in "$stage\Velocity.exe", "$stage\vdm-nmhost.exe", "$stage\nodejs\node.exe", "$other\Velocity.exe") { Copy-Item "$env:WINDIR\System32\ping.exe" $f }
    Copy-Item "$root\target\debug\vdmcore.exe" $stage
    & $iscc /Q "/DStage=$stage" "/DOutDir=$work" "/DAppName=$name" "/DRunName=$name" "/DLinkScheme=$name" "/DAppGuid=$id" /DAppVersion=9.8.7 /DSetupName=setup "$root\installer\velocity.iss"
    Check ($LASTEXITCODE -eq 0) 'test installer compiled'
    $env:VDM_DATA_DIR = "$work\data"; $env:VDM_PIPE_NAME = $name + [guid]::NewGuid().ToString('N'); $env:VDM_NO_TRAY = '1'

    Check ((Go "$work\setup.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', '/LANG=english', "/DIR=`"$app`"", '/TASKS="startup"')) -eq 0) 'installed'
    $e = Get-ItemProperty $key
    Check ($e.DisplayName -eq $name -and $e.DisplayVersion -eq '9.8.7' -and $e.Publisher) 'Programs and Features: name, version, publisher'
    Check ($e.DisplayIcon -eq "$app\Velocity.exe" -and $e.EstimatedSize -gt 0) 'Programs and Features: icon and size'
    Check ((Get-ItemProperty "HKCU:\Software\Classes\$name\shell\open\command").'(default)' -eq "`"$app\Velocity.exe`" `"%1`"") 'links to Velocity registered'
    Check ($e.URLInfoAbout -and $e.HelpLink -and $e.URLUpdateInfo) 'Programs and Features: project links'
    Check (-not $e.SystemComponent) 'Programs and Features: entry is not hidden'
    Check ($e.UninstallString -eq "`"$app\unins000.exe`"" -and (Test-Path "$app\unins000.exe")) 'uninstaller installed and registered'
    $lnk = "$menu\Uninstall $name.lnk"
    Check ((Test-Path $lnk) -and (New-Object -ComObject WScript.Shell).CreateShortcut($lnk).TargetPath -eq "$app\unins000.exe") 'Start menu shortcut opens the uninstaller'

    function Start-Core {
        Remove-Item "$work\data\*token*" -ErrorAction SilentlyContinue
        $p = Start-Process "$app\vdmcore.exe" '--background' -PassThru -WindowStyle Hidden
        $until = (Get-Date).AddSeconds(15)
        while (-not (Get-ChildItem "$work\data" -Filter *token* -ErrorAction SilentlyContinue) -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 100 }
        Start-Sleep -Milliseconds 500
        $p
    }
    # Install again while everything is open, with a "browser" that keeps starting the bridge.
    $open = @(); foreach ($f in "$app\Velocity.exe", "$app\vdm-nmhost.exe", "$app\nodejs\node.exe") { $open += Start-Process $f '-n 300 127.0.0.1' -PassThru -WindowStyle Hidden }
    $far = Start-Process "$other\Velocity.exe" '-n 300 127.0.0.1' -PassThru -WindowStyle Hidden
    $open += Start-Core; $started += $open; $started += $far
    $loop = Start-Process powershell -ArgumentList '-NoProfile', '-Command', "while (`$true) { try { Start-Process '$app\vdm-nmhost.exe' '-n 2 127.0.0.1' -WindowStyle Hidden -ErrorAction Stop } catch {}; Start-Sleep -Milliseconds 200 }" -PassThru -WindowStyle Hidden
    $started += $loop
    Start-Sleep -Seconds 1
    Check (-not ($open | Where-Object HasExited)) 'programs are running before the second installation'
    Check ((Go "$work\setup.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', '/LANG=english', '/TASKS="startup"', "/LOG=`"$work\again.log`"")) -eq 0) 'installed again over the running programs'
    Stop-Process -Id $loop.Id -Force; Start-Sleep -Milliseconds 300
    $again = Get-Content "$work\again.log" -Raw
    Check (-not ($open | Where-Object { -not $_.HasExited })) 'the old programs were closed'
    Check (-not $far.HasExited) 'same-named program in another folder left alone while installing'
    $again -split "`n" | Where-Object { $_ -match 'Ending .*vdmcore\.exe|Could not list|Need to restart Windows\? Yes' } | ForEach-Object { "   log: $($_.Trim())" }
    Check ($again -notmatch 'Ending .*vdmcore\.exe' -and $again -notmatch 'Could not list' -and $again -notmatch 'Need to restart Windows\? Yes') 'vdmcore stopped cleanly, no restart needed'
    foreach ($f in 'Velocity.exe', 'vdmcore.exe', 'vdm-nmhost.exe', 'nodejs\node.exe') { Check ((Get-FileHash "$app\$f").Hash -eq (Get-FileHash "$stage\$f").Hash) "$f in place" }
    Check (-not (Test-Path "$app\vdm-nmhost.exe.old")) 'no old bridge left'

    foreach ($f in "$app\Velocity.exe", "$app\vdm-nmhost.exe", "$app\nodejs\node.exe") { $started += Start-Process $f '-n 300 127.0.0.1' -PassThru -WindowStyle Hidden }
    $outside = Start-Process "$other\Velocity.exe" '-n 300 127.0.0.1' -PassThru -WindowStyle Hidden; $started += $outside
    $core = Start-Core; $started += $core
    Check (-not ($started | Where-Object { $_.HasExited -and $open -notcontains $_ -and $_ -ne $loop })) 'programs are running'

    Check ((Go "$app\unins000.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$work\uninstall.log`"")) -eq 0) 'uninstalled while the programs were open'
    $until = (Get-Date).AddSeconds(20)
    while ((Test-Path $app) -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 200 }
    $log = Get-Content "$work\uninstall.log" -Raw
    Check (-not (Test-Path $app)) 'program folder removed completely'
    Check ($log -notmatch 'Ending .*vdmcore\.exe' -and $log -notmatch 'Could not list') 'vdmcore stopped cleanly, not ended'
    Check (-not $outside.HasExited) 'same-named program in another folder left alone'
    Check (-not (Test-Path $key)) 'Programs and Features entry removed'
    Check (-not ((Test-Path $lnk) -or (Test-Path "$menu\$name.lnk"))) 'Start menu shortcuts removed'
    Check (-not (Test-Path "HKCU:\Software\Classes\$name")) 'links to Velocity removed'
    Check (-not (Get-ItemProperty $runKey).$name) 'sign-in entry removed'
    if ($dataExisted) { Check (Test-Path $realData) 'settings and download list kept' }
    'PASS: the uninstaller is registered with Windows and leaves nothing behind.'
} finally {
    $started | Where-Object { -not $_.HasExited } | ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
    if (Test-Path "$app\unins000.exe") { $null = Go "$app\unins000.exe" @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'); Start-Sleep -Seconds 2 }
    $env:VDM_DATA_DIR, $env:VDM_PIPE_NAME, $env:VDM_NO_TRAY = $saved
    Remove-ItemProperty $runKey $name -ErrorAction SilentlyContinue
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
