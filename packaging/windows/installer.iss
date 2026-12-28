; The Windows installer, made with Inno Setup from the tested release binary.
; scripts/package-windows.py runs it, with AppVersion, Program and Launcher.
; It installs for the current user, so Windows never asks for an administrator.
;
; The program installs itself, as it does for install.ps1 and in the same
; folder: /update and /update rollback work whichever of the two was used.

#if !defined(AppVersion) || !defined(Program) || !defined(Launcher)
  #error Run scripts/package-windows.py, which gives AppVersion, Program and Launcher
#endif
#define AppName "RoomKit Code"
#define AppExe "RoomKit Code.exe"
#define Command "roomkit-code.exe"
#define Site "https://github.com/roomkit-live/roomkit-code"

[Setup]
; Never change AppId: a later installer finds the installed version by it.
AppId={{75FE5C3E-5560-45B7-A7D2-631B56DAF8AB}
AppName={#AppName}
AppVersion={#AppVersion}
; Updates from the application leave the version of this installer behind.
AppVerName={#AppName}
AppPublisher=RoomKit
AppPublisherURL={#Site}
AppSupportURL={#Site}/issues
AppUpdatesURL={#Site}/releases
VersionInfoVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\roomkit-code
; The folder of install.ps1: another one would be a second installation.
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ShowLanguageDialog=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17134
WizardStyle=modern
SetupIconFile=icon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
; Open sessions keep their version until they end.
CloseApplications=no
RestartApplications=no
ChangesEnvironment=yes
Compression=lzma2/max
SolidCompression=yes
LZMAUseSeparateProcess=yes
OutputDir=..\..\dist
OutputBaseFilename=roomkit-code-Windows-Setup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[CustomMessages]
en.AddToPath=Add roomkit-code to the PATH, for use in a terminal
fr.AddToPath=Ajouter roomkit-code au PATH, pour l'utiliser dans un terminal
en.CannotInstall=RoomKit Code could not be installed in %1. If that folder holds a roomkit-code.exe from elsewhere, move it away and try again.
fr.CannotInstall=RoomKit Code n'a pas pu être installé dans %1. Si ce dossier contient un roomkit-code.exe venu d'ailleurs, déplacez-le puis réessayez.
en.QuitFirst=RoomKit Code is running. Close its windows and terminal sessions, then click Retry.
fr.QuitFirst=RoomKit Code est ouvert. Fermez ses fenêtres et ses sessions de terminal, puis cliquez sur Réessayer.

[Tasks]
Name: "addtopath"; Description: "{cm:AddToPath}"
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Program}"; DestName: "{#Command}"; Flags: dontcopy
Source: "{#Launcher}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
Source: "icon.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The window has the same identity: pinned to the taskbar, it reopens from here.
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\icon.ico"; AppUserModelID: "live.roomkit.Code"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\icon.ico"; AppUserModelID: "live.roomkit.Code"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; The program and its versions only: conversations, settings and accounts stay.
Type: files; Name: "{app}\{#Command}"
Type: filesandordirs; Name: "{app}\.roomkit-code"
Type: dirifempty; Name: "{app}"

[Code]
const
  EnvironmentKey = 'Environment';

// Before Setup changes anything: a refusal leaves the computer as it was.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Status: Integer;
begin
  Result := '';
  ExtractTemporaryFile('{#Command}');
  if not Exec(ExpandConstant('{tmp}\{#Command}'), ExpandConstant('--install-dir "{app}"'), '',
              SW_HIDE, ewWaitUntilTerminated, Status) or (Status <> 0) then
    Result := FmtMessage(CustomMessage('CannotInstall'), [ExpandConstant('{app}')]);
end;

// The user's PATH without this folder, whatever its case and final backslash.
function PathWithout(Path, Folder: String): String;
var
  Entry: String;
  Position: Integer;
begin
  Result := '';
  while Path <> '' do
  begin
    Position := Pos(';', Path);
    if Position = 0 then
      Position := Length(Path) + 1;
    Entry := Copy(Path, 1, Position - 1);
    Delete(Path, 1, Position);
    if (Entry <> '') and (CompareText(RemoveBackslashUnlessRoot(Entry), Folder) <> 0) then
    begin
      if Result <> '' then
        Result := Result + ';';
      Result := Result + Entry;
    end;
  end;
end;

procedure ChangePath(Add: Boolean);
var
  Path, Folder, Changed: String;
begin
  Folder := ExpandConstant('{app}');
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', Path) then
    Path := '';
  Changed := PathWithout(Path, Folder);
  if Add then
  begin
    if Changed <> '' then
      Changed := Changed + ';';
    Changed := Changed + Folder;
  end;
  if Changed <> Path then
    RegWriteExpandStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', Changed);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    ChangePath(True);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    ChangePath(False);
end;

function InUse(FileName: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  if FileExists(FileName) then
    try
      // Windows refuses to open the file of a running program for writing.
      Stream := TFileStream.Create(FileName, fmOpenReadWrite or fmShareExclusive);
      Stream.Free;
    except
      Result := True;
    end;
end;

// The command, or an earlier version that a session opened before an update runs.
function Running: Boolean;
var
  Search: TFindRec;
  Versions: String;
begin
  Result := InUse(ExpandConstant('{app}\{#Command}'));
  Versions := ExpandConstant('{app}\.roomkit-code\versions\');
  if FindFirst(Versions + '*', Search) then
    try
      repeat
        // An update moves the file of a running program that it cannot replace.
        if InUse(Versions + Search.Name + '\{#Command}') or InUse(Versions + Search.Name + '\replaced') then
          Result := True;
      until not FindNext(Search);
    finally
      FindClose(Search);
    end;
end;

// The uninstaller does not close sessions: it would leave half of the program behind.
function InitializeUninstall: Boolean;
begin
  Result := True;
  while Result and Running do
    Result := SuppressibleMsgBox(CustomMessage('QuitFirst'), mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;
