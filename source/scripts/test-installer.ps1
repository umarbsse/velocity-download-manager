<#
.SYNOPSIS
  Tests ..\installer\DownloadManager_Setup_x64.exe on this machine, then removes it:
  1. silent per-user install into a temporary folder with the browser and
     start-up options: files, shortcut, uninstall entry, sign-in entry and
     browser registration are checked;
  2. the installed Velocity and vdmcore run (isolated data folder and pipe)
     and the window opens;
  3. upgrade over the running service: the installer stops vdmcore cleanly,
     replaces the files and, with /LAUNCH, starts Velocity again;
  4. silent uninstall: program folder, shortcut, uninstall entry, sign-in
     entry and browser registration are gone; user data is kept unless
     /DELETEDATA is given (checked only when no real data folder existed
     before the test; a folder the test created is removed at the end).
  Refuses to run when Velocity is already installed or its sign-in entry exists.
#>
param([string]$Setup = (Join-Path (Split-Path -Parent (Split-Path -Parent $PSScriptRoot)) 'installer\DownloadManager_Setup_x64.exe'),
      [string]$Work = (Join-Path $env:TEMP 'vdm-installer-test'))
$ErrorActionPreference = 'Stop'
$appId = '{6C1B8E52-3F0A-4F6B-9B7E-6E2D0C4A9F31}_is1'
$uninstKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$appId"
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$hostKeys = 'Google\Chrome', 'Microsoft\Edge', 'Mozilla' | ForEach-Object { "HKCU:\Software\$_\NativeMessagingHosts\com.velocity_dm.nmhost" }
$realData = Join-Path $env:LOCALAPPDATA 'Velocity'

function Check($ok, $what) { if (-not $ok) { throw "FAILED: $what" }; "ok: $what" }
# Wait for that process only: Start-Process -Wait would also wait for programs
# it starts (Velocity after /LAUNCH or the final page), which keep running.
function Start-AndWait($file, $argList) {
    $p = Start-Process $file -ArgumentList $argList -PassThru
    $p.WaitForExit()
    $p
}
function RunValue { (Get-ItemProperty $runKey -ErrorAction SilentlyContinue).VelocityDM }

if ((Test-Path $uninstKey) -or (Test-Path ($uninstKey -replace '^HKCU', 'HKLM'))) { throw 'Velocity is already installed; uninstall it before running this test.' }
if (RunValue) { throw 'A VelocityDM sign-in entry already exists; not touching it.' }
if (-not (Test-Path $Setup)) { throw "missing $Setup" }
Remove-Item $Work -Recurse -Force -ErrorAction SilentlyContinue
$app = Join-Path $Work 'app'
New-Item -ItemType Directory -Force $Work | Out-Null
$dataExisted = Test-Path $realData
try {
    # 1. Install.
    $p = Start-AndWait $Setup '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', '/LANG=english', "/DIR=`"$app`"", '/TASKS="browser,startup"', "/LOG=`"$Work\install.log`""
    Check ($p.ExitCode -eq 0) "installer exit code 0 (got $($p.ExitCode))"
    foreach ($f in 'Velocity.exe', 'vdmcore.exe', 'vdm-nmhost.exe', 'vdm.exe', 'LICENSE.txt', 'README.txt', 'THIRD-PARTY-NOTICES.txt', 'browser-extension\chromium\manifest.json', 'de\Velocity.resources.dll', 'unins000.exe',
               'yt-dlp.exe', 'yt-dlp-THIRD-PARTY-LICENSES.txt', 'ffmpeg\ffmpeg.exe', 'ffmpeg\LICENSE.txt', 'nodejs\node.exe', 'nodejs\LICENSE.txt', 'skins\Badges.vdmskin') {
        Check (Test-Path (Join-Path $app $f)) "installed $f"
    }
    $ytv = & (Join-Path $app 'yt-dlp.exe') --version
    Check ($ytv -match '^\d{4}\.\d') "bundled yt-dlp runs ($ytv)"
    $ffv = & (Join-Path $app 'ffmpeg\ffmpeg.exe') -hide_banner -version | Select-Object -First 1
    Check ($ffv -match '^ffmpeg version') "bundled FFmpeg runs ($ffv)"
    Check (Test-Path $uninstKey) 'uninstall entry'
    Check ((Get-ItemProperty $uninstKey).DisplayVersion -match '^\d') "version $((Get-ItemProperty $uninstKey).DisplayVersion)"
    $lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Velocity Download Manager.lnk'
    Check (Test-Path $lnk) 'Start menu shortcut'
    $unLnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Uninstall Velocity Download Manager.lnk'
    Check (Test-Path $unLnk) 'Start menu uninstall shortcut'
    Check ((RunValue) -eq "`"$app\vdmcore.exe`" --background") "sign-in entry: $(RunValue)"
    foreach ($k in $hostKeys) { Check (Test-Path $k) "browser registration $k" }
    $chromium = Get-Content (Join-Path $realData 'nmhost\chromium.json') -Raw -ErrorAction SilentlyContinue
    if (-not $chromium) { $chromium = (Get-ItemProperty $hostKeys[0]).'(default)' | ForEach-Object { Get-Content $_ -Raw } }
    Check ($chromium -match [regex]::Escape(($app -replace '\\', '\\'))) 'browser bridge points at the installed vdm-nmhost.exe'

    # 2. Run the installed programs (isolated data and pipe).
    $env:VDM_DATA_DIR = Join-Path $Work 'data'
    $env:VDM_PIPE_NAME = 'vdm-installer-test-' + [guid]::NewGuid().ToString('N')
    $env:VDM_NO_TRAY = '1'
    $env:VDM_UI_SNAPSHOT_DIR = Join-Path $Work 'snaps'
    Remove-Item Env:VDM_CORE_PATH -ErrorAction SilentlyContinue
    $ui = Start-Process (Join-Path $app 'Velocity.exe') -PassThru
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline -and -not (Test-Path "$env:VDM_UI_SNAPSHOT_DIR\Velocity Download Manager.png")) { Start-Sleep -Milliseconds 300 }
    Check (Test-Path "$env:VDM_UI_SNAPSHOT_DIR\Velocity Download Manager.png") 'installed Velocity opened its window'
    $core = Get-CimInstance Win32_Process -Filter "Name='vdmcore.exe'" | Where-Object { $_.ExecutablePath -eq (Join-Path $app 'vdmcore.exe') }
    Check ($null -ne $core) 'Velocity started the installed vdmcore.exe'
    Check ((& (Join-Path $app 'vdm.exe') --version) -match 'vdm') 'vdm.exe runs'

    # 3. Upgrade over the running service; /LAUNCH starts Velocity again.
    Stop-Process -Id $ui.Id -Force
    $before = (Get-Item (Join-Path $app 'vdmcore.exe')).LastWriteTimeUtc
    Start-Sleep -Seconds 1
    $p = Start-AndWait $Setup '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', '/LAUNCH', "/LOG=`"$Work\upgrade.log`""
    Check ($p.ExitCode -eq 0) "upgrade exit code 0 (got $($p.ExitCode))"
    Check ($null -eq (Get-Process -Id $core.ProcessId -ErrorAction SilentlyContinue)) 'upgrade stopped the running vdmcore cleanly'
    Check ((Get-Content "$Work\upgrade.log" -Raw) -match [regex]::Escape($app)) 'upgrade went to the same folder'
    Check ((RunValue) -eq "`"$app\vdmcore.exe`" --background") 'sign-in entry kept'
    $deadline = (Get-Date).AddSeconds(20); $relaunched = $null
    while ((Get-Date) -lt $deadline -and -not $relaunched) {
        $relaunched = Get-CimInstance Win32_Process -Filter "Name='Velocity.exe'" | Where-Object { $_.ExecutablePath -eq (Join-Path $app 'Velocity.exe') }
        Start-Sleep -Milliseconds 300
    }
    Check ($null -ne $relaunched) '/LAUNCH started Velocity after the silent upgrade'
    Stop-Process -Id $relaunched.ProcessId -Force
    $p = Start-AndWait (Join-Path $app 'vdmcore.exe') '--shutdown'
    Check ($p.ExitCode -eq 0) 'vdmcore --shutdown'

    # 4. Uninstall (keeping data), checking /DELETEDATA with a marker if safe.
    Remove-Item Env:VDM_DATA_DIR, Env:VDM_PIPE_NAME, Env:VDM_NO_TRAY, Env:VDM_UI_SNAPSHOT_DIR
    $markerTest = -not $dataExisted
    $p = Start-AndWait (Join-Path $app 'unins000.exe') '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
    Check ($p.ExitCode -eq 0) 'uninstaller exit code 0'
    $deadline = (Get-Date).AddSeconds(30)
    # The uninstaller continues from a temporary copy of itself: wait for its end.
    while ((Get-Date) -lt $deadline -and ((Test-Path (Join-Path $app 'Velocity.exe')) -or (Test-Path $uninstKey))) { Start-Sleep -Milliseconds 300 }
    Start-Sleep -Seconds 1
    Check (-not (Test-Path (Join-Path $app 'Velocity.exe'))) 'program files removed'
    Check (-not (Test-Path $uninstKey)) 'uninstall entry removed'
    Check (-not ((Test-Path $lnk) -or (Test-Path $unLnk))) 'shortcuts removed'
    Check (-not (RunValue)) 'sign-in entry removed'
    foreach ($k in $hostKeys) { Check (-not (Test-Path $k)) "browser registration removed $k" }
    if ($markerTest) {
        # Second round: install, put a marker in the data folder, uninstall with /DELETEDATA.
        $p = Start-AndWait $Setup '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER', "/DIR=`"$app`"", '/TASKS=""'
        Check ($p.ExitCode -eq 0) 'reinstall without options'
        Check (-not (RunValue)) 'no sign-in entry without the option'
        Check (-not (Test-Path $hostKeys[0])) 'no browser registration without the option'
        New-Item -ItemType Directory -Force $realData | Out-Null
        Set-Content (Join-Path $realData 'installer-test-marker.txt') 'test'
        $p = Start-AndWait (Join-Path $app 'unins000.exe') '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/DELETEDATA'
        $deadline = (Get-Date).AddSeconds(30)
        while ((Get-Date) -lt $deadline -and (Test-Path $realData)) { Start-Sleep -Milliseconds 300 }
        Check (-not (Test-Path $realData)) '/DELETEDATA removed the data folder'
    } else { 'skipped: /DELETEDATA check (a real data folder exists and is left alone)' }
    'PASS: install, run, upgrade and uninstall behave as expected.'
} finally {
    Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -like "$app\*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    if (Test-Path (Join-Path $app 'unins000.exe')) { Start-AndWait (Join-Path $app 'unins000.exe') @('/VERYSILENT', '/SUPPRESSMSGBOXES') | Out-Null }
    # Only a data folder this test created (browser registration files) is removed.
    if (-not $dataExisted) { Remove-Item $realData -Recurse -Force -ErrorAction SilentlyContinue }
}
