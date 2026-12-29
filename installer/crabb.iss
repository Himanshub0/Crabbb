#define MyAppName "Crabb"
#define MyAppVersion "0.1.0"
#define MyAppPublisher "Himanshub0"
#define MyAppURL "https://github.com/Himanshub0/Crabbb"
#define MyAppExeName "crabb.exe"

[Setup]
AppId={{8E3C1D42-7B9A-4F65-9C2E-1A4D6F8B0E23}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=Crabb-Setup-{#MyAppVersion}
SetupIconFile=..\assets\crabb.ico
UninstallDisplayIcon={app}\crabb.ico
UninstallDisplayName={#MyAppName}
Compression=lzma2/normal
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "startup"; Description: "Launch {#MyAppName} automatically when Windows starts"; GroupDescription: "Startup:"

[Files]
Source: "..\native\target\release\crabb.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\vendor\onnxruntime\lib\onnxruntime.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\vendor\onnxruntime\lib\onnxruntime_providers_shared.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\crabb.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\models\silero_vad.onnx"; DestDir: "{app}\models"; Flags: ignoreversion
Source: "..\models\moonshine-v2-small\*"; DestDir: "{app}\models\moonshine-v2-small"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\crabb.ico"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\crabb.ico"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Crabb"; ValueData: """{app}\{#MyAppExeName}"""; Flags: uninsdeletevalue; Tasks: startup

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "taskkill.exe"; Parameters: "/IM {#MyAppExeName} /F"; Flags: runhidden; RunOnceId: "KillCrabbOnUninstall"
