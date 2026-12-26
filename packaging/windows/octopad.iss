; Per-user installer for OctoPad: no administrator rights, so in-app updates
; need no UAC. It keeps its own AppId and autostart value so it installs cleanly
; alongside any legacy Python installation.
; Build: ISCC.exe /DMyVersion=<version> /DMyExe=<path to octopad.exe> packaging\windows\octopad.iss

#ifndef MyVersion
  #error Pass /DMyVersion=<version>
#endif
#ifndef MyExe
  #error Pass /DMyExe=<path to octopad.exe>
#endif

[Setup]
AppId={{3017AAB3-72FF-49B2-A7DC-70394FAF8B3E}
AppName=OctoPad
AppVersion={#MyVersion}
AppPublisher=SamVivan and the OctoPad contributors
AppPublisherURL=https://github.com/SamVivan1/octopad-rs
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\OctoPad
DisableProgramGroupPage=yes
DisableDirPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\octopad.exe
SetupIconFile=..\..\crates\octopad-app\assets\octopad.ico
Compression=lzma2
SolidCompression=yes
OutputDir=Output
OutputBaseFilename=OctoPad-Setup-{#MyVersion}

[InstallDelete]
; Remove legacy binary name from 0.1.x upgrades.
Type: files; Name: "{app}\octopad-app.exe"

[Files]
Source: "{#MyExe}"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: "autostart"; Description: "Start OctoPad in the tray when I sign in"

[Icons]
Name: "{userprograms}\OctoPad"; Filename: "{app}\octopad.exe"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "OctoPad"; ValueData: """{app}\octopad.exe"" --hidden"; Tasks: autostart; Flags: uninsdeletevalue

[Run]
; No skipifsilent: this is what restarts the app after an in-app update.
Filename: "{app}\octopad.exe"; Flags: nowait
