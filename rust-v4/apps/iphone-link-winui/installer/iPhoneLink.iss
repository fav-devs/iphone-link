; Installer for iPhone Link's WinUI 3 app (Inno Setup 6.3 or later).
;
; build.ps1 -Installer runs this with:
;   /DAppVersion=5.2.0 /DPlatform=x64|ARM64 /DSourceDir=<publish folder> /DOutputDir=<dist>
;
; It installs the published folder (the app, the .NET and Windows App SDK
; runtimes, the engine DLL and web/) to Program Files, adds a Start menu
; shortcut and an uninstaller. Settings and pairing records are kept in
; %LOCALAPPDATA%\iPhoneLink, so updating or uninstalling keeps them.
;
; The output is named ...-Installer.exe, not ...-Setup.exe: the original
; Windows app's updater (5.1.0 and earlier) takes any release file with
; "setup" in its name as its own update.

#ifndef AppVersion
  #error Pass /DAppVersion=<version>
#endif
#ifndef Platform
  #define Platform "x64"
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=<publish folder>
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

#define AppName "iPhone Link"
#define AppExe "iPhoneLink.exe"

[Setup]
; Never change AppId: it is how an update finds the installed copy.
AppId={{99B479FA-5A8A-4DF8-BBEB-C025F4B10CED}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Favour (fav-devs)
AppPublisherURL=https://github.com/fav-devs/iphone-link
AppSupportURL=https://github.com/fav-devs/iphone-link/issues
AppUpdatesURL=https://github.com/fav-devs/iphone-link/releases
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\iPhone Link (WinUI)
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=admin
#if Platform == "ARM64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
MinVersion=10.0.17763
WizardStyle=modern
SetupIconFile=..\Assets\AppIcon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName} (WinUI)
OutputDir={#OutputDir}
OutputBaseFilename=iPhone-Link-WinUI-{#Platform}-v{#AppVersion}-Installer
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[InstallDelete]
; The pages the engine serves; replaced whole so no old page is left behind.
Type: filesandordirs; Name: "{app}\web"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
