; Velocity Download Manager installer (Inno Setup 6).
; Built by scripts\build-release.ps1, which passes AppVersion, Stage (the
; folder with every file to install) and OutDir.
;
; Installs to C:\Program Files (asks for administrator rights); /CURRENTUSER
; installs without them to %LOCALAPPDATA%\Programs. A per-user installation made
; by version 0.6.2 or earlier is removed first (MoveOldInstall). Settings and the download list live in
; %LOCALAPPDATA%\Velocity and are kept on upgrade; uninstalling asks whether to
; delete them. Downloaded files are never touched.
;
; Command line (besides Inno Setup's own /SILENT, /VERYSILENT, /DIR=, /TASKS=):
;   /LAUNCH      start Velocity when a silent install finishes (used by updates)
;   /DELETEDATA  (uninstaller) also delete settings and the download list

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef Stage
  #define Stage "..\out\stage"
#endif
#ifndef OutDir
  #define OutDir "..\..\installer"
#endif
; The project page, shown by Windows in the program's details (nothing connects to it).
#define AppUrl "https://github.com/umarbsse/velocity-download-manager"
; The test scripts pass their own name, ids and run name to stay clear of a real installation.
#ifndef AppName
  #define AppName "Velocity Download Manager"
#endif
; Never change AppId: upgrades find the existing installation through it.
#ifndef AppGuid
  #define AppGuid "{6C1B8E52-3F0A-4F6B-9B7E-6E2D0C4A9F31}"
#endif
#ifndef OldGuid
  #define OldGuid AppGuid
#endif
#ifndef RunName
  #define RunName "VelocityDM"
#endif
; Links such as vdm:https://… open Velocity, which always asks first.
#ifndef LinkScheme
  #define LinkScheme "vdm"
#endif
#ifndef SetupName
  #define SetupName "DownloadManager_Setup_x64"
#endif

[Setup]
AppId={{#AppGuid}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Velocity Download Manager contributors
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
VersionInfoVersion={#AppVersion}
VersionInfoProductName={#AppName}
DefaultDirName={autopf}\Velocity Download Manager
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=commandline
UsePreviousPrivileges=no
; The sign-in entry belongs to the user who installs.
UsedUserAreasWarning=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#OutDir}
OutputBaseFilename={#SetupName}
SetupIconFile=..\assets\velocity.ico
; The entry in Settings > Apps and Control Panel > Programs and Features.
Uninstallable=yes
CreateUninstallRegKey=yes
UninstallDisplayIcon={app}\Velocity.exe
UninstallDisplayName={#AppName}
LicenseFile=..\..\LICENSE
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
; Everything running from the program folder is closed in PrepareToInstall
; (CloseVelocity); vdmcore.exe saves download progress first. The Restart
; Manager handles other programs that hold a file.
CloseApplications=yes
RestartApplications=no
ShowLanguageDialog=auto

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "arabic"; MessagesFile: "compiler:Languages\Arabic.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
russian.TaskBrowser=Подключить Velocity к Chrome, Edge, Firefox и другим браузерам (мост браузера)
russian.TaskStartup=Запускать Velocity в фоне при входе в Windows
russian.TaskGroupOptions=Параметры:
russian.AskDeleteData=Удалить также параметры Velocity и список загрузок?%n%nЗагруженные файлы не удаляются.
russian.LaunchVelocity=Запустить Velocity Download Manager
english.TaskBrowser=Connect Velocity to Chrome, Edge, Firefox and other browsers (browser bridge)
english.TaskStartup=Start Velocity in the background when I sign in to Windows
english.TaskGroupOptions=Options:
english.AskDeleteData=Also delete your Velocity settings and download list?%n%nDownloaded files are not deleted.
english.LaunchVelocity=Start Velocity Download Manager
german.TaskBrowser=Velocity mit Chrome, Edge, Firefox und anderen Browsern verbinden (Browser-Brücke)
german.TaskStartup=Velocity beim Anmelden bei Windows im Hintergrund starten
german.TaskGroupOptions=Optionen:
german.AskDeleteData=Auch Ihre Velocity-Einstellungen und die Download-Liste löschen?%n%nHeruntergeladene Dateien werden nicht gelöscht.
german.LaunchVelocity=Velocity Download Manager starten
spanish.TaskBrowser=Conectar Velocity con Chrome, Edge, Firefox y otros navegadores (puente con el navegador)
spanish.TaskStartup=Iniciar Velocity en segundo plano al iniciar sesión en Windows
spanish.TaskGroupOptions=Opciones:
spanish.AskDeleteData=¿Eliminar también la configuración y la lista de descargas de Velocity?%n%nLos archivos descargados no se eliminan.
spanish.LaunchVelocity=Iniciar Velocity Download Manager
french.TaskBrowser=Connecter Velocity à Chrome, Edge, Firefox et aux autres navigateurs (passerelle navigateur)
french.TaskStartup=Démarrer Velocity en arrière-plan à l'ouverture de session Windows
french.TaskGroupOptions=Options :
french.AskDeleteData=Supprimer aussi les paramètres et la liste des téléchargements de Velocity ?%n%nLes fichiers téléchargés ne sont pas supprimés.
french.LaunchVelocity=Démarrer Velocity Download Manager
brazilianportuguese.TaskBrowser=Conectar o Velocity ao Chrome, Edge, Firefox e outros navegadores (ponte com o navegador)
brazilianportuguese.TaskStartup=Iniciar o Velocity em segundo plano ao entrar no Windows
brazilianportuguese.TaskGroupOptions=Opções:
brazilianportuguese.AskDeleteData=Excluir também as configurações e a lista de downloads do Velocity?%n%nOs arquivos baixados não são excluídos.
brazilianportuguese.LaunchVelocity=Iniciar o Velocity Download Manager
arabic.TaskBrowser=توصيل Velocity بـ Chrome وEdge وFirefox والمتصفحات الأخرى (جسر المتصفح)
arabic.TaskStartup=تشغيل Velocity في الخلفية عند تسجيل الدخول إلى Windows
arabic.TaskGroupOptions=الخيارات:
arabic.AskDeleteData=هل تريد أيضًا حذف إعدادات Velocity وقائمة التنزيلات؟%n%nلا يتم حذف الملفات المنزلة.
arabic.LaunchVelocity=تشغيل Velocity Download Manager

[Tasks]
Name: "browser"; Description: "{cm:TaskBrowser}"; GroupDescription: "{cm:TaskGroupOptions}"
Name: "startup"; Description: "{cm:TaskStartup}"; GroupDescription: "{cm:TaskGroupOptions}"; Flags: unchecked
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\Velocity.exe"
Name: "{autoprograms}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\Velocity.exe"; Tasks: desktopicon
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\Velocity.exe"; Check: HadDesktopIcon

[Registry]
Root: HKA; Subkey: "Software\Classes\{#LinkScheme}"; ValueType: string; ValueData: "URL:{#AppName}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\{#LinkScheme}"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\{#LinkScheme}\DefaultIcon"; ValueType: string; ValueData: "{app}\Velocity.exe,0"
Root: HKA; Subkey: "Software\Classes\{#LinkScheme}\shell\open\command"; ValueType: string; ValueData: """{app}\Velocity.exe"" ""%1"""
; Same value vdmcore writes for Options → General → "Start Velocity when I sign in".
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#RunName}"; ValueData: """{app}\vdmcore.exe"" --background"; Tasks: startup
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#RunName}"; ValueData: """{app}\vdmcore.exe"" --background"; Check: HadStartup

[Run]
Filename: "{app}\vdm-nmhost.exe"; Parameters: "--register"; Flags: runhidden waituntilterminated runasoriginaluser; Tasks: browser
Filename: "{app}\Velocity.exe"; Description: "{cm:LaunchVelocity}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\Velocity.exe"; Flags: nowait runasoriginaluser; Check: LaunchAfterSilent

[UninstallDelete]
; Files vdmcore may have created in the program folder.
Type: filesandordirs; Name: "{app}\browser-extension"
; Left behind when yt-dlp updates itself ("Update yt-dlp" in Options).
Type: files; Name: "{app}\vdm-nmhost.exe.old"
Type: files; Name: "{app}\yt-dlp.exe.old"
Type: files; Name: "{app}\yt-dlp.exe.new"

[Code]
var
  OldStartup, OldDesktopIcon: Boolean;
  MovedBridges: TStringList;

{ Choices taken over from the per-user installation that is being replaced. }
function HadStartup: Boolean;
begin
  Result := OldStartup;
end;

function HadDesktopIcon: Boolean;
begin
  Result := OldDesktopIcon;
end;

function HasParam(const Name: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), Name) = 0 then
      Result := True;
end;

function LaunchAfterSilent: Boolean;
begin
  Result := WizardSilent and HasParam('/LAUNCH');
end;

{ Stop a running vdmcore cleanly (downloads are paused and resume later). }
procedure StopService(const Dir: String);
var
  Code: Integer;
begin
  if FileExists(Dir + '\vdmcore.exe') then
    Exec(Dir + '\vdmcore.exe', '--shutdown', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

{ End programs running from Dir (the program folder), so that no file stays
  locked. OnlyName = '' means every program except the uninstaller. Programs with
  the same name in other folders are left alone. }
procedure EndPrograms(const Dir, OnlyName: String);
var
  Locator, Service, Found, Process: Variant;
  Prefix, Path, Name, Id: String;
  I, Round, Left, Code: Integer;
begin
  Prefix := Lowercase(AddBackslash(Dir));
  try
    Locator := CreateOleObject('WbemScripting.SWbemLocator');
    Service := Locator.ConnectServer('.', 'root\CIMV2');
    for Round := 1 to 28 do
    begin
      Left := 0;
      Found := Service.ExecQuery('SELECT * FROM Win32_Process WHERE ExecutablePath IS NOT NULL');
      for I := 0 to Found.Count - 1 do
      begin
        try
          Process := Found.ItemIndex(I);
          Path := Process.ExecutablePath;
          Path := Lowercase(Path);
          Name := ExtractFileName(Path);
          if (Pos(Prefix, Path) = 1) and (Pos('unins', Name) <> 1) and
             ((OnlyName = '') or (CompareText(Name, OnlyName) = 0)) then
          begin
            Left := Left + 1;
            Id := Process.ProcessId;
            { The window is asked to close first, so it can save its layout. }
            if (CompareText(Name, 'Velocity.exe') = 0) and (Round <= 8) then
            begin
              if Round = 1 then
                Exec(ExpandConstant('{sys}\taskkill.exe'), '/PID ' + Id, '', SW_HIDE, ewWaitUntilTerminated, Code);
            end
            else
            begin
              Log('Ending ' + Path);
              Process.Terminate;
            end;
          end;
        except
          { It ended by itself in the meantime. }
        end;
      end;
      if Left = 0 then
        Break;
      Sleep(250);
    end;
  except
    Log('Could not list running programs: ' + GetExceptionMessage);
  end;
end;

{ Close all of Velocity in Dir before its files are replaced. Browsers start the
  bridge again at once when it ends, and the bridge and the window start vdmcore:
  so the bridge is moved out of the way first (possible while it runs) and
  vdmcore is stopped last. }
procedure CloseVelocity(const Dir: String);
var
  Bridge: String;
begin
  if (Dir = '') or not DirExists(Dir) then
    Exit;
  Bridge := AddBackslash(Dir) + 'vdm-nmhost.exe';
  if FileExists(Bridge) then
  begin
    DeleteFile(Bridge + '.old');
    if RenameFile(Bridge, Bridge + '.old') then
      MovedBridges.Add(Bridge);
  end;
  EndPrograms(Dir, 'vdm-nmhost.exe');
  EndPrograms(Dir, 'vdm-nmhost.exe.old');
  EndPrograms(Dir, 'Velocity.exe');
  StopService(Dir);
  EndPrograms(Dir, '');
end;

{ Folder of the installation this one replaces ('' = none). }
function InstalledDir: String;
begin
  Result := '';
  if not RegQueryStringValue(HKA, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#AppGuid}_is1', 'InstallLocation', Result) then
    Result := '';
  Result := RemoveBackslash(Result);
end;

function InitializeSetup: Boolean;
begin
  MovedBridges := TStringList.Create;
  Result := True;
end;

{ Put the bridge back where no new one was installed (Setup was cancelled or failed). }
procedure DeinitializeSetup;
var
  I: Integer;
begin
  if MovedBridges = nil then
    Exit;
  for I := 0 to MovedBridges.Count - 1 do
    if FileExists(MovedBridges[I]) or not RenameFile(MovedBridges[I] + '.old', MovedBridges[I]) then
      DeleteFile(MovedBridges[I] + '.old');
end;

{ Versions up to 0.6.2 were installed per user. Remove that copy, so there are
  not two; settings and the download list stay. It runs as the signed-in user:
  its folder is writable without administrator rights. }
procedure MoveOldInstall;
var
  Key, OldDir, Uninstaller: String;
  Code, I: Integer;
begin
#ifndef TestMove
  if not IsAdminInstallMode then
    Exit;
#endif
  Key := 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#OldGuid}_is1';
  if not RegQueryStringValue(HKCU, Key, 'UninstallString', Uninstaller) then
    Exit;
  Uninstaller := RemoveQuotes(Uninstaller);
  if not FileExists(Uninstaller) then
    Exit;
  OldDir := RemoveBackslash(ExtractFileDir(Uninstaller));
  if CompareText(OldDir, RemoveBackslash(WizardDirValue)) = 0 then
    Exit;
  Log('Removing the per-user installation in ' + OldDir);
  OldStartup := RegValueExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', '{#RunName}');
  OldDesktopIcon := FileExists(ExpandConstant('{userdesktop}\{#AppName}.lnk'));
  { The bridge stays in place here: the old uninstaller runs it to unregister. }
  EndPrograms(OldDir, 'vdm-nmhost.exe');
  EndPrograms(OldDir, 'Velocity.exe');
  if not ExecAsOriginalUser(Uninstaller, '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART', '', SW_HIDE, ewWaitUntilTerminated, Code) then
    Exit;
  { The uninstaller goes on from a temporary copy of itself: wait for its end. }
  for I := 1 to 120 do
  begin
    if not RegKeyExists(HKCU, Key) and not FileExists(Uninstaller) then
      Break;
    Sleep(500);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  MoveOldInstall;
  if CompareText(InstalledDir, RemoveBackslash(WizardDirValue)) <> 0 then
    CloseVelocity(InstalledDir);
  CloseVelocity(RemoveBackslash(WizardDirValue));
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
  DataDir: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    { Browsers must not start the bridge again, and neither the bridge nor the
      window may start vdmcore again after it was stopped. }
    if FileExists(ExpandConstant('{app}\vdm-nmhost.exe')) then
      Exec(ExpandConstant('{app}\vdm-nmhost.exe'), '--unregister', '', SW_HIDE, ewWaitUntilTerminated, Code);
    EndPrograms(ExpandConstant('{app}'), 'vdm-nmhost.exe');
    EndPrograms(ExpandConstant('{app}'), 'Velocity.exe');
    StopService(ExpandConstant('{app}'));
    EndPrograms(ExpandConstant('{app}'), '');
    RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', '{#RunName}');
  end;
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{localappdata}\Velocity');
    if DirExists(DataDir) then
      if HasParam('/DELETEDATA') or
         ((not UninstallSilent) and
          (MsgBox(CustomMessage('AskDeleteData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES)) then
        DelTree(DataDir, True, True, True);
  end;
end;
