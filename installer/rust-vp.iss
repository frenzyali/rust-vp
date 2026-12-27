; Installer for rust-vp, made with Inno Setup 6 (https://jrsoftware.org/isinfo.php).
; Build:  iscc /DAppVersion=0.0.1 installer\rust-vp.iss      (the CI does this; needs dist\ filled first)
; Installs for the current user only: no administrator rights and no UAC prompt.

#ifndef AppVersion
  #define AppVersion "0.0.1"
#endif

[Setup]
; A fixed id so that a newer installer replaces an older install instead of installing next to it.
AppId={{8F3B2A64-5C1D-4E7A-9B0F-2D6E4A1C7F35}
AppName=rust-vp
AppVersion={#AppVersion}
AppVerName=rust-vp {#AppVersion}
AppPublisher=rust-vp contributors
AppPublisherURL=https://github.com/frenzyali/rust-vp
AppSupportURL=https://github.com/frenzyali/rust-vp/issues
; File details of the installer itself (code signing requires the product name and version).
VersionInfoVersion={#AppVersion}
VersionInfoProductName=rust-vp
VersionInfoProductVersion={#AppVersion}
VersionInfoProductTextVersion={#AppVersion}
DefaultDirName={autopf}\rust-vp
DefaultGroupName=rust-vp
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\assets\icon\rust-vp.ico
UninstallDisplayIcon={app}\rust-vp.ico
LicenseFile=..\LICENSE
OutputDir=..\installer-out
OutputBaseFilename=rust-vp-setup
ChangesAssociations=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; Flags: unchecked
Name: "openwith"; Description: "Show rust-vp in the ""Open with"" list of video and audio files"

[Files]
Source: "..\dist\rust-vp.exe"; DestDir: "{app}"; Flags: ignoreversion
; The video library, loaded at run time (LGPL): it must sit next to the program.
Source: "..\dist\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\icon\rust-vp.ico"; DestDir: "{app}"; Flags: ignoreversion
; Licenses: our own (Apache-2.0), and the text and source information for libmpv.
Source: "..\LICENSE"; DestDir: "{app}\licenses"; DestName: "LICENSE-rust-vp.txt"; Flags: ignoreversion
Source: "..\assets\licenses\*.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\rust-vp"; Filename: "{app}\rust-vp.exe"; IconFilename: "{app}\rust-vp.ico"
Name: "{autodesktop}\rust-vp"; Filename: "{app}\rust-vp.exe"; IconFilename: "{app}\rust-vp.ico"; Tasks: desktopicon

[Registry]
; The program identity ("ProgID") that the file types below point at.
Root: HKCU; Subkey: "Software\Classes\rust-vp.media"; ValueType: string; ValueName: ""; ValueData: "Media file"; Flags: uninsdeletekey; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\rust-vp.media\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\rust-vp.ico"; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\rust-vp.media\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\rust-vp.exe"" ""%1"""; Tasks: openwith

; Show rust-vp in the "Open with" list of each file type (Windows does not let an installer
; take over the default silently: choose "Always" in Open with, or Settings > Default apps).
Root: HKCU; Subkey: "Software\Classes\.mp4\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.mkv\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.avi\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.mov\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.webm\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.wmv\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.flv\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.m4v\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.mpg\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.mpeg\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.ts\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.m2ts\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.ogv\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.3gp\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.mp3\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.flac\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.ogg\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.wav\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.m4a\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKCU; Subkey: "Software\Classes\.opus\OpenWithProgids"; ValueType: string; ValueName: "rust-vp.media"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith

; Also list rust-vp under Settings > Apps > Default apps.
Root: HKCU; Subkey: "Software\rust-vp\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "rust-vp"; Flags: uninsdeletekey; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "A fast, simple video player"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mp4"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mkv"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".avi"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mov"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".webm"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".wmv"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".flv"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".m4v"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mpg"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mpeg"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ts"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".m2ts"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ogv"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".3gp"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".mp3"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".flac"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".ogg"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".wav"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".m4a"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\rust-vp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".opus"; ValueData: "rust-vp.media"; Tasks: openwith
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "rust-vp"; ValueData: "Software\rust-vp\Capabilities"; Flags: uninsdeletevalue; Tasks: openwith

[Run]
Filename: "{app}\rust-vp.exe"; Description: "Start rust-vp"; Flags: nowait postinstall skipifsilent unchecked
; "Update now" in the app runs this installer with /SILENT /startapp=1: start the new version again.
Filename: "{app}\rust-vp.exe"; Flags: nowait; Check: StartAfterUpdate

; The settings file (%APPDATA%\rust-vp\settings.json) is left alone when uninstalling: it is the
; user's own data (recent files, where each movie was left off).

; Last, because the comments above are not allowed in here.
[Code]
function StartAfterUpdate: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:startapp|0}') = '1');
end;
