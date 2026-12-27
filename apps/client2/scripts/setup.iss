; Respire Windows installer.
; Compiled by scripts/build-installer.ps1 via ISCC with defines:
;   /DAppVersion=1.2.3  /DArch=amd64|arm64  /DOutputBaseName=respire-windows-<arch>-setup
; Requires dist/respire-windows-<arch>.exe, dist/LICENSE.txt, dist/THIRD_PARTY_NOTICES.txt
; (from scripts/build.ps1) and the staged dist/bootstrap payload.

#ifndef AppVersion
#define AppVersion "0.0.0-dev"
#endif
#ifndef Arch
#define Arch "amd64"
#endif
#ifndef OutputBaseName
#define OutputBaseName "respire-windows-" + Arch + "-setup"
#endif
#define AppGuid "AFCA612B-7DD5-4380-8DD2-ADE8E2DA28C4"
; Braces must come from the define value: a literal "{{#AppGuid}" gets
; mangled by ISPP brace escaping.
#define AppIdValue "{{" + AppGuid + "}"
#define AppUninstallKey "{" + AppGuid + "}_is1"
; VERSIONINFO resources need a numeric version; strip any prerelease suffix.
#define Dash Pos("-", AppVersion)
#if Dash > 0
#define NumVersion Copy(AppVersion, 1, Dash - 1) + ".0"
#else
#define NumVersion AppVersion + ".0"
#endif

[Setup]
AppId={#AppIdValue}
AppName=Respire
AppVersion={#AppVersion}
AppVerName=Respire {#AppVersion}
AppPublisher=Risense AI
DefaultDirName={localappdata}\Programs\Respire
PrivilegesRequired=lowest
UsePreviousAppDir=no
MinVersion=0,10.0
WizardStyle=modern
DisableWelcomePage=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
DisableFinishedPage=yes
AppMutex=Local\RespireClient2Singleton
; Keep Restart Manager enabled so pre-PR builds without RespireClient2Singleton close during upgrades.
CloseApplications=yes
RestartApplications=no
AllowNoIcons=yes
Compression=lzma2/max
SolidCompression=yes
OutputDir=..\dist
OutputBaseFilename={#OutputBaseName}
VersionInfoVersion={#NumVersion}
VersionInfoProductVersion={#NumVersion}
VersionInfoProductName=Respire
VersionInfoCompany=Risense AI
VersionInfoDescription=Respire Windows installer
VersionInfoCopyright=Copyright 2026 Respire contributors
UninstallDisplayName=Respire
UninstallDisplayIcon={app}\Respire.exe
SetupLogging=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zh"; MessagesFile: "locales\zh-CN\ChineseSimplified.isl"

[CustomMessages]
en.WebView2ManualNote=Microsoft Edge WebView2 Runtime could not be installed automatically. Please install it from the official page (developer.microsoft.com/microsoft-edge/webview2) before starting Respire.

[Files]
Source: "..\dist\respire-windows-{#Arch}.exe"; DestDir: "{app}"; DestName: "Respire.exe"; Flags: ignoreversion
Source: "..\dist\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\THIRD_PARTY_NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
#if FileExists("..\dist\bootstrap\bootstrap.json")
Source: "..\dist\bootstrap\*"; DestDir: "{app}\bootstrap"; Flags: ignoreversion recursesubdirs createallsubdirs
#endif

[InstallDelete]
Type: files; Name: "{app}\Respire.exe.old.*"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "respire"; ValueData: """{app}\Respire.exe"" --tray"; Check: IsFreshInstall; Flags: uninsdeletevalue

[Icons]
Name: "{autoprograms}\Respire"; Filename: "{app}\Respire.exe"; Check: not WizardNoIcons
Name: "{autodesktop}\Respire"; Filename: "{app}\Respire.exe"; Check: not WizardNoIcons

[Run]
Filename: "{app}\Respire.exe"; Parameters: "{code:InstallLaunchArgs}"; Check: ShouldLaunchAfterInstall; Flags: nowait runasoriginaluser

[Code]
const
  WebView2MinVersion = '86.0.622.0';
  // Official Evergreen Bootstrapper link (MicrosoftEdgeWebview2Setup.exe).
  WebView2BootstrapperURL = 'https://go.microsoft.com/fwlink/?linkid=2124703';
  WebView2ClientsKey = 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

var
  WebView2Failed: Boolean;
  UninstallPathAdded: Boolean;
  FreshInstall: Boolean;

function OpenEvent(Access: LongWord; Inherit: BOOL; Name: String): THandle;
  external 'OpenEventW@kernel32.dll stdcall';
function OpenMutex(Access: LongWord; Inherit: BOOL; Name: String): THandle;
  external 'OpenMutexW@kernel32.dll stdcall';
function SetEvent(Handle: THandle): BOOL;
  external 'SetEvent@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

function IsFreshInstall(): Boolean;
begin
  Result := FreshInstall;
end;

function ShouldLaunchAfterInstall(): Boolean;
begin
  Result := not WizardSilent or (ExpandConstant('{param:LAUNCHAFTER|0}') = '1');
end;

function InstallLaunchArgs(Param: String): String;
begin
  Result := '';
  if ExpandConstant('{param:TRAY|0}') = '1' then
    Result := '--tray';
end;

procedure CloseDesktop;
var
  Handle: THandle;
  Elapsed, RC: Integer;
begin
  Handle := OpenEvent($0002, False, 'Local\RespireClient2QuitEvent');
  if Handle <> 0 then begin
    SetEvent(Handle);
    CloseHandle(Handle);
  end;
  Elapsed := 0;
  repeat
    Handle := OpenMutex($00100000, False, 'Local\RespireClient2Singleton');
    if Handle = 0 then
      Exit;
    CloseHandle(Handle);
    Sleep(100);
    Elapsed := Elapsed + 100;
  until Elapsed >= 3000;
  Log('Desktop did not exit gracefully; terminating default instance PID if it matches ' + ExpandConstant('{localappdata}\Programs\Respire\Respire.exe'));
  Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -WindowStyle Hidden -Command "$pidFile = Join-Path $env:LOCALAPPDATA ''Respire\client2.pid''; if (Test-Path -LiteralPath $pidFile) { $raw = (Get-Content -LiteralPath $pidFile -Raw).Trim(); $id = 0; if ([int]::TryParse($raw, [ref]$id) -and $id -gt 0) { $t = Join-Path $env:LOCALAPPDATA ''Programs\Respire\Respire.exe''; $p = Get-Process -Id $id -ErrorAction SilentlyContinue; if ($p -and $p.Path -ieq $t) { Stop-Process -Id $id -Force } } }"',
    '', SW_HIDE, ewWaitUntilTerminated, RC);
end;

function InitializeSetup(): Boolean;
begin
  FreshInstall := not RegKeyExists(HKCU,
    'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#AppUninstallKey}') and
    not FileExists(ExpandConstant('{localappdata}\Programs\Respire\Respire.exe')) and
    not RegValueExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Run', 'respire') and
    not RegValueExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', 'respire');
  // AppMutex is checked at startup, before PrepareToInstall can run.
  CloseDesktop;
  Result := True;
end;

{ --- small helpers --------------------------------------------------------- }

function NextNum(var S: String): Int64;
var
  P: Integer; T: String;
begin
  P := Pos('.', S);
  if P > 0 then begin
    T := Copy(S, 1, P - 1);
    S := Copy(S, P + 1, MaxInt);
  end else begin
    T := S;
    S := '';
  end;
  Result := StrToIntDef(Trim(T), 0);
end;

{ <0 if A<B, 0 if equal, >0 if A>B }
function CompareVersion(A, B: String): Integer;
var
  NA, NB: Int64;
begin
  Result := 0;
  while (Result = 0) and ((A <> '') or (B <> '')) do begin
    NA := NextNum(A);
    NB := NextNum(B);
    if NA < NB then
      Result := -1
    else if NA > NB then
      Result := 1;
  end;
end;

procedure BroadcastSettingChange;
begin
  { HWND_BROADCAST ($FFFF), WM_SETTINGCHANGE ($001A) }
  SendMessage($FFFF, $001A, 0, 0);
end;

{ --- WebView2 -------------------------------------------------------------- }

function WebView2Installed(): Boolean;
var
  Pv: String;
begin
  Result := False;
  if RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\' + WebView2ClientsKey, 'pv', Pv) or
     RegQueryStringValue(HKLM, WebView2ClientsKey, 'pv', Pv) or
     RegQueryStringValue(HKCU, WebView2ClientsKey, 'pv', Pv) then
    Result := (Trim(Pv) <> '') and (CompareVersion(Trim(Pv), WebView2MinVersion) >= 0);
end;

{ --- PATH ------------------------------------------------------------------ }

function PathEntry(): String;
begin
  Result := ExpandConstant('{%USERPROFILE}') + '\.rsrs\bin';
end;

procedure AddUserPath;
var
  Path, NewPath, Entry: String;
  HadPath: Boolean;
begin
  Entry := PathEntry();
  HadPath := RegQueryStringValue(HKCU, 'Environment', 'Path', Path);
  if not HadPath then
    Path := '';
  if Pos(';' + Lowercase(Entry) + ';', ';' + Lowercase(Trim(Path)) + ';') > 0 then begin
    { Keep any ownership marker from an earlier installation. }
    Log('PATH already contains ' + Entry + '; retaining its ownership marker');
    Exit;
  end;
  NewPath := Trim(Path);
  if NewPath = '' then
    NewPath := Entry
  else if Copy(NewPath, Length(NewPath), 1) = ';' then
    NewPath := NewPath + Entry
  else
    NewPath := NewPath + ';' + Entry;
  if not RegWriteExpandStringValue(HKCU, 'Environment', 'Path', NewPath) then
    RaiseException('Cannot update user PATH');
  if not RegWriteDWordValue(HKCU, 'Software\Respire\Installer', 'PathAdded', 1) then
    RaiseException('Cannot record user PATH ownership');
  if not HadPath then
    RegWriteDWordValue(HKCU, 'Software\Respire\Installer', 'PathWasAbsent', 1);
  BroadcastSettingChange;
  Log('added ' + Entry + ' to user PATH');
end;

procedure RemoveUserPath;
var
  Path, Rest, Piece, NewPath, Entry: String;
  P: Integer;
  Found, HadTrailingSemi: Boolean;
  WasAbsent: Cardinal;
begin
  if not UninstallPathAdded then
    Exit;
  WasAbsent := 0;
  RegQueryDwordValue(HKCU, 'Software\Respire\Installer', 'PathWasAbsent', WasAbsent);
  Entry := Lowercase(PathEntry());
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Path) then begin
    RegDeleteValue(HKCU, 'Software\Respire\Installer', 'PathAdded');
    RegDeleteValue(HKCU, 'Software\Respire\Installer', 'PathWasAbsent');
    Exit;
  end;
  Found := False;
  HadTrailingSemi := (Path <> '') and (Copy(Path, Length(Path), 1) = ';');
  NewPath := '';
  Rest := Path;
  while Rest <> '' do begin
    P := Pos(';', Rest);
    if P > 0 then begin
      Piece := Copy(Rest, 1, P - 1);
      Rest := Copy(Rest, P + 1, MaxInt);
    end else begin
      Piece := Rest;
      Rest := '';
    end;
    if Lowercase(Trim(Piece)) = Entry then
      Found := True
    else if (Piece <> '') or (Rest <> '') then begin
      if NewPath <> '' then
        NewPath := NewPath + ';';
      NewPath := NewPath + Piece;
    end;
  end;
  if HadTrailingSemi and (NewPath <> '') then
    NewPath := NewPath + ';';
  if not Found then begin
    RegDeleteValue(HKCU, 'Software\Respire\Installer', 'PathAdded');
    RegDeleteValue(HKCU, 'Software\Respire\Installer', 'PathWasAbsent');
    Exit;
  end;
  if (NewPath = '') and (WasAbsent = 1) then
    RegDeleteValue(HKCU, 'Environment', 'Path')
  else if not RegWriteExpandStringValue(HKCU, 'Environment', 'Path', NewPath) then
    RaiseException('Cannot update user PATH');
  if not RegDeleteValue(HKCU, 'Software\Respire\Installer', 'PathAdded') then
    RaiseException('Cannot clear user PATH ownership');
  RegDeleteValue(HKCU, 'Software\Respire\Installer', 'PathWasAbsent');
  BroadcastSettingChange;
  Log('removed ' + PathEntry() + ' from user PATH');
end;

{ --- lifecycle -------------------------------------------------------------- }

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  RC: Integer;
begin
  Result := '';
  CloseDesktop;
  if WebView2Installed() then begin
    Log('WebView2 Runtime present');
    Exit;
  end;
  Log('WebView2 Runtime missing; running bootstrapper');
  try
    DownloadTemporaryFile(WebView2BootstrapperURL, 'MicrosoftEdgeWebview2Setup.exe', '', nil);
    if Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install',
      '', SW_HIDE, ewWaitUntilTerminated, RC) and (RC = 0) then
      Log('WebView2 bootstrapper succeeded')
    else begin
      WebView2Failed := True;
      Log(Format('WebView2 bootstrapper failed (rc=%d); install continues', [RC]));
    end;
  except
    WebView2Failed := True;
    Log('WebView2 download failed; install continues');
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then begin
    AddUserPath;
    if FreshInstall then
      RegDeleteValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run', 'respire');
    if WebView2Failed and (not WizardSilent) then
      MsgBox(ExpandConstant('{cm:WebView2ManualNote}'), mbInformation, MB_OK);
  end;
end;

function InitializeUninstall(): Boolean;
var
  Marker: Cardinal;
begin
  Result := True;
  UninstallPathAdded := RegQueryDwordValue(HKCU, 'Software\Respire\Installer', 'PathAdded', Marker) and (Marker = 1);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then begin
    RemoveUserPath;
    RegDeleteKeyIfEmpty(HKCU, 'Software\Respire\Installer');
  end;
end;
