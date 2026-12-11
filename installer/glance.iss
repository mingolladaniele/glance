; Per-user installer for Glance, built by scripts/build-installer.ps1 (Inno Setup 6).
; No admin rights: installs to %LOCALAPPDATA%\Programs\Glance, Start menu shortcut, uninstall entry in Settings > Apps.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

[Setup]
AppId={{6E0C2F4B-8F3A-4C59-9B57-2D1A6C0E7F31}
AppName=Glance
AppVersion={#AppVersion}
AppVerName=Glance {#AppVersion}
AppPublisher=Daniele Mingolla
AppPublisherURL=https://github.com/mingolladaniele/glance
DefaultDirName={autopf}\Glance
DisableProgramGroupPage=yes
DisableDirPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
OutputDir=..\target\installer
OutputBaseFilename=glance-setup-{#AppVersion}
SetupIconFile=..\resources\glance.ico
UninstallDisplayIcon={app}\glance.exe
UninstallDisplayName=Glance
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=no

[Tasks]
Name: "startup"; Description: "Start Glance when I sign in"

[Files]
Source: "..\target\release\glance.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Glance"; Filename: "{app}\glance.exe"; WorkingDir: "{app}"; Comment: "Today at a glance: calendar, tasks, mail"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Glance"; ValueData: """{app}\glance.exe"""; Tasks: startup

[Run]
Filename: "{app}\glance.exe"; Description: "Start Glance now"; Flags: nowait postinstall

[Code]
const
  WM_CLOSE = $0010;
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  ApprovedKey = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run';

procedure CloseGlance();
var
  Wnd: HWND;
  I: Integer;
begin
  Wnd := FindWindowByClassName('GlanceWnd');
  if Wnd = 0 then
    Exit;
  PostMessage(Wnd, WM_CLOSE, 0, 0);
  for I := 1 to 50 do
  begin
    Sleep(100);
    if FindWindowByClassName('GlanceWnd') = 0 then
      Break;
  end;
  Sleep(300);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseGlance();
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Data: String;
begin
  if (CurStep = ssPostInstall) and not WizardIsTaskSelected('startup') then
  begin
    RegDeleteValue(HKCU, RunKey, 'Glance');
    Data := ExpandConstant('{userappdata}\Glance');
    ForceDirectories(Data);
    SaveStringToFile(Data + '\autostart.init', '1', False);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    CloseGlance();
    RegDeleteValue(HKCU, RunKey, 'Glance');
    RegDeleteValue(HKCU, ApprovedKey, 'Glance');
  end;
end;
