; Lens Kinema for Windows: installs for the current user, with no administrator prompt.
; The workflow passes the version and the folder with the files:
;   iscc /DAppVersion=0.3.0 "/DSource=dist\Lens Kinema" app\installer\lens-kinema.iss
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef Source
  #define Source "..\..\dist\Lens Kinema"
#endif

[Setup]
; the same id in every version: a newer one installs over the older one
AppId={{6C0B2E1B-0F5D-4C1B-9E0A-5C6D3B7A9F21}
AppName=Lens Kinema
AppVersion={#AppVersion}
AppPublisher=Caio Damasceno de Carvalho
AppPublisherURL=https://github.com/CaioDamascenoLK/lens-kinema
AppUpdatesURL=https://github.com/CaioDamascenoLK/lens-kinema/releases/latest
PrivilegesRequired=lowest
DefaultDirName={autopf}\Lens Kinema
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=LensKinema-Setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\Lens Kinema.exe
UninstallDisplayName=Lens Kinema
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; an open Lens Kinema is asked to close first, so its file can be replaced
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\Lens Kinema"; Filename: "{app}\Lens Kinema.exe"
Name: "{autodesktop}\Lens Kinema"; Filename: "{app}\Lens Kinema.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\Lens Kinema.exe"; Description: "{cm:LaunchProgram,Lens Kinema}"; Flags: nowait postinstall skipifsilent
