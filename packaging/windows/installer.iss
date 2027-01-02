#ifndef AppVersion
  #define AppVersion "0.1.1"
#endif
#ifndef StageDir
  #define StageDir "stage"
#endif
#ifndef OutDir
  #define OutDir "dist"
#endif

[Setup]
AppId={{8E9B7D1A-4C2E-4A31-9F2C-1A7D6B5E3C01}
AppName=librequake-rs
AppVersion={#AppVersion}
AppPublisher=librequake-rs contributors
AppPublisherURL=https://github.com/felipezbofh/Quake_Rust
DefaultDirName={autopf}\librequake-rs
DefaultGroupName=librequake-rs
DisableProgramGroupPage=yes
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile={#StageDir}\LICENSE
OutputDir={#OutDir}
OutputBaseFilename=librequake-rs-{#AppVersion}-windows-x86_64-setup
SetupIconFile={#StageDir}\librequake-rs.ico
UninstallDisplayIcon={app}\librequake-rs.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StageDir}\librequake-rs.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\librequake-rs.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\scripts\fetch_assets.ps1"; DestDir: "{app}\scripts"; Flags: ignoreversion
Source: "{#StageDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\assets\librequake\*"; DestDir: "{app}\assets\librequake"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\librequake-rs"; Filename: "{app}\librequake-rs.exe"; WorkingDir: "{app}"; IconFilename: "{app}\librequake-rs.ico"
Name: "{group}\Fetch Map Assets"; Filename: "powershell.exe"; Parameters: "-NoExit -ExecutionPolicy Bypass -File ""{app}\scripts\fetch_assets.ps1"""; WorkingDir: "{app}"
Name: "{autodesktop}\librequake-rs"; Filename: "{app}\librequake-rs.exe"; WorkingDir: "{app}"; IconFilename: "{app}\librequake-rs.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\librequake-rs.exe"; Description: "{cm:LaunchProgram,librequake-rs}"; Flags: nowait postinstall skipifsilent
