; Inno Setup script for ABDM-rs.
; Built in CI with: ISCC.exe installer\abdm-rs.iss /DAppVersion=2026.1222.201635 /DWinVersion=2026.1222.2016.0
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
; PE version resource needs 4 numeric fields <= 65535 (timestamp version shortened to yyyy.MMdd.HHmm.0).
#ifndef WinVersion
  #define WinVersion "0.0.0.0"
#endif

#define AppName "ABDM-rs"
#define AppPublisher "ID-VerNe"
#define AppExeName "abdm-rs.exe"
#define ProjectUrl "https://github.com/ID-VerNe/abdm-rs"

[Setup]
AppId={{B6F2A8C4-3E5D-4A97-9C1B-7D2E6F4A8C10}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#ProjectUrl}
AppSupportURL={#ProjectUrl}/issues
AppUpdatesURL={#ProjectUrl}/releases
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=abdm-rs-{#AppVersion}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
CloseApplications=force
RestartApplications=yes
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExeName}
SetupIconFile=..\crates\abdm-app\resources\app.ico
VersionInfoVersion={#WinVersion}
VersionInfoProductName={#AppName}
VersionInfoDescription={#AppName} installer

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(AppName, '&', '&&')}}"; Flags: nowait postinstall
