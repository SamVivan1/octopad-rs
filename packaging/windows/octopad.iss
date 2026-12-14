; Per-user installer for the Rust app: no administrator rights, so in-app
; updates need no UAC. It has its own AppId, folder and autostart value, so it
; installs next to the Python app instead of replacing it.
; Build: ISCC.exe /DMyVersion=<version> /DMyExe=<path to octopad-app.exe> packaging\windows\octopad.iss

#ifndef MyVersion
  #error Pass /DMyVersion=<version>
#endif
#ifndef MyExe
  #error Pass /DMyExe=<path to octopad-app.exe>
#endif

[Setup]
AppId={{3017AAB3-72FF-49B2-A7DC-70394FAF8B3E}
AppName=OctoPad
AppVersion={#MyVersion}
AppPublisher=SamVivan and the OctoPad contributors
AppPublisherURL=https://github.com/SamVivan1/octopad-rs
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\OctoPad Rust
DisableProgramGroupPage=yes
DisableDirPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\octopad-app.exe
SetupIconFile=..\..\crates\octopad-app\assets\octopad.ico
Compression=lzma2
SolidCompression=yes
OutputDir=Output
OutputBaseFilename=OctoPad-Setup-{#MyVersion}

[Files]
Source: "{#MyExe}"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: "autostart"; Description: "Start OctoPad in the tray when I sign in"

[Icons]
Name: "{userprograms}\OctoPad"; Filename: "{app}\octopad-app.exe"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "OctoPad"; ValueData: """{app}\octopad-app.exe"" --hidden"; Tasks: autostart; Flags: uninsdeletevalue

[Run]
; No skipifsilent: this is what restarts the app after an in-app update.
Filename: "{app}\octopad-app.exe"; Flags: nowait
