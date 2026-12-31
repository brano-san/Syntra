#ifndef SyntraVersion
  #error SyntraVersion is required
#endif
#ifndef Binary
  #error Binary is required
#endif
#ifdef Trial
  #define Product "Syntra Installer Test " + Trial
  #define Identity "Syntra.Installer.Test." + Trial
#else
  #define Product "Syntra"
  #define Identity "Syntra.Desktop.2DAC1805-20D1-489E-AEC8-CA97C67D0F92"
#endif

[Setup]
AppId={#Identity}
AppName={#Product}
AppVersion={#SyntraVersion}
AppPublisher=Syntra
AppPublisherURL=https://github.com/brano-san/syntra
VersionInfoCompany=Syntra
VersionInfoVersion={#SyntraVersion}.0
VersionInfoProductVersion={#SyntraVersion}.0
DefaultDirName={localappdata}\Programs\{#Product}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\syntra.exe
SetupIconFile=..\..\assets\icon\syntra.ico
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
CloseApplications=no
RestartApplications=no
OutputBaseFilename=syntra-{#SyntraVersion}-x86_64-setup
#ifndef Trial
SignTool=syntra
SignedUninstaller=yes
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Files]
Source: "{#Binary}"; DestDir: "{app}"; DestName: "syntra.exe"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\THIRD-PARTY.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\{#Product}"; Filename: "{app}\syntra.exe"; WorkingDir: "{app}"; AppUserModelID: "io.github.brano-san.syntra"

[UninstallDelete]
Type: files; Name: "{app}\.syntra-running.lock"
Type: files; Name: "{app}\.syntra-update.lock"

[CustomMessages]
english.NewerVersion=This folder contains a newer version of Syntra. Choose a different folder.
russian.NewerVersion=В этой папке уже есть более новая версия Syntra. Выберите другую папку.
english.Unrelated=This folder contains a different program. Choose an empty folder.
russian.Unrelated=В этой папке уже есть другая программа. Выберите пустую папку.

[Code]
function DirIsEmpty(const Folder: String): Boolean;
var
  Entry: TFindRec;
begin
  Result := False;
  if FindFirst(AddBackslash(Folder) + '*', Entry) then begin
    try
      repeat
        if (Entry.Name <> '.') and (Entry.Name <> '..') then Exit;
      until not FindNext(Entry);
      Result := True;
    finally
      FindClose(Entry);
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Target, Previous: String;
  Installed, Incoming: Int64;
begin
  Result := '';
  if not RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#Identity}_is1', 'InstallLocation', Previous) then
    Previous := '';
  if (CompareText(RemoveBackslashUnlessRoot(Previous), ExpandConstant('{app}')) <> 0) and
    DirExists(ExpandConstant('{app}')) and not DirIsEmpty(ExpandConstant('{app}')) then begin
    Result := CustomMessage('Unrelated');
    Exit;
  end;
  Target := ExpandConstant('{app}\syntra.exe');
  if FileExists(Target) then begin
    if not GetPackedVersion(Target, Installed) then
      Result := CustomMessage('Unrelated')
    else if StrToVersion('{#SyntraVersion}.0', Incoming) and (ComparePackedVersion(Installed, Incoming) > 0) then
      Result := CustomMessage('NewerVersion');
  end;
end;
