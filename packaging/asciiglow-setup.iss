; ASCII Glow's Windows installer (Inno Setup 7), for the current user, no admin.
; Built by sign-windows.ps1 from one folder with asciiglow.exe (already signed) and
; the files the Windows workflow puts in asciiglow-setup-files.zip:
;   ISCC /DAppVersion=0.6.0 [/DSign "/Sasciiglow=<command> $f"] asciiglow-setup.iss
#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif

[Setup]
; The app reads this entry (src/win/setup.rs): never change the AppId.
AppId=asciiglow
AppName=ASCII Glow
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}
AppPublisher=Nibdi
AppPublisherURL=https://github.com/Nibdi/asciiglow
DefaultDirName={localappdata}\Programs\asciiglow
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
DisableWelcomePage=yes
; Always asked, with the folder of an earlier install filled in. Picking another one
; moves ASCII Glow (RemoveOldCopy).
DisableDirPage=no
AllowUNCPath=no
DirExistsWarning=no
DisableProgramGroupPage=yes
DisableReadyPage=yes
ArchiveExtraction=enhanced/nopassword
WizardStyle=modern dynamic
SetupIconFile=asciiglow.ico
WizardSmallImageFile=setup-small.png
WizardSmallImageFileDynamicDark=setup-small.png
WizardImageFile=setup-side.png
WizardImageFileDynamicDark=setup-side.png
ChangesEnvironment=yes
WizardSizePercent=100
UninstallDisplayIcon={app}\asciiglow.exe
UninstallDisplayName=ASCII Glow
CloseApplications=no
OutputBaseFilename=asciiglow-setup
OutputDir=output
Compression=lzma2
SolidCompression=yes
#ifdef Sign
SignTool=asciiglow
SignedUninstaller=yes
#endif

[Tasks]
Name: saver; Description: "Use ASCII Glow as my screensaver"
Name: ffmpeg; Description: "Download ffmpeg (34 MB), needed for videos"; Check: not HasFfmpeg

[Files]
Source: "asciiglow.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "asciiglow.exe"; DestDir: "{app}"; DestName: "asciiglow.scr"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[UninstallDelete]
; Left by an in-app update that was cut off.
Type: files; Name: "{app}\asciiglow.scr.new"
Type: files; Name: "{app}\asciiglow.scr.old"
Type: files; Name: "{app}\asciiglow.exe.old"
Type: dirifempty; Name: "{app}"

[Icons]
Name: "{userprograms}\ASCII Glow Settings"; Filename: "{app}\asciiglow.exe"; Parameters: "/c"; WorkingDir: "{app}"

[Run]
Filename: "{app}\asciiglow.exe"; Parameters: "/c"; Description: "Open ASCII Glow Settings"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\asciiglow.exe"; Parameters: "--setup-restore"; Flags: runhidden waituntilterminated; RunOnceId: "restore"

[Messages]
FinishedHeadingLabel=ASCII Glow is ready
WizardSelectTasks=Install ASCII Glow
SelectTasksDesc=A screensaver that turns your videos and pictures into glowing ASCII art.
SelectTasksLabel2=Choose what setup should do, then click Install.
WizardSelectDir=Install ASCII Glow
SelectDirDesc=A screensaver that turns your videos and pictures into glowing ASCII art.
SelectDirLabel3=ASCII Glow will be installed in this folder. Most people can keep it.

[Code]
procedure CloseAsciiGlow;
var Code: Integer;
begin
  { An open program cannot be deleted, so close it first. }
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM asciiglow.exe /IM asciiglow.scr', '', SW_HIDE, ewWaitUntilTerminated, Code);
  if Code = 0 then Sleep(500);
end;

function DefaultDir: String;
begin
  Result := ExpandConstant('{localappdata}\Programs\asciiglow');
end;

{ Installed by setup before, now registered in Windows' app list. }
function HasSetupInstall: Boolean;
begin
  Result := RegKeyExists(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\asciiglow_is1');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseAsciiGlow;
  { A setup that was cut off leaves an uninstaller Windows does not know; without
    this the next one would add a second (unins001). Only in our own folder. }
  if not HasSetupInstall and (CompareText(ExtractFileName(ExpandConstant('{app}')), 'asciiglow') = 0)
      and FileExists(ExpandConstant('{app}\asciiglow.exe')) then begin
    DeleteFile(ExpandConstant('{app}\unins000.exe'));
    DeleteFile(ExpandConstant('{app}\unins000.dat'));
    DeleteFile(ExpandConstant('{app}\unins000.msg'));
    DelTree(ExpandConstant('{app}\is-*.tmp'), False, True, False);
  end;
  Result := '';
end;

const
  FfUrl = 'https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.7z';
  FfHash = '835b9a733445ba7a56a37a26cf7bde84e2f3ce7da2a8ec984276bb2abb1b922c';
  FfDir = 'ffmpeg-9.1-essentials_build';
var
  FfNote: TNewStaticText;
  Page: TDownloadWizardPage;
  Unpack: TExtractionWizardPage;
  FfReady, Raised, SaverFailed: Boolean;

{ One ffmpeg for all programs, in the per-user programs folder and on PATH. }
function FfHome: String;
begin
  Result := ExpandConstant('{localappdata}\Programs\ffmpeg');
end;

{ The same places the app looks in. }
function HasFfmpeg: Boolean;
begin
  Result := (FileSearch('ffmpeg.exe', GetEnv('PATH')) <> '')
    or FileExists(ExpandConstant('{localappdata}\Microsoft\WinGet\Links\ffmpeg.exe'))
    or FileExists(FfHome + '\bin\ffmpeg.exe');
end;

procedure AddToPath(Dir: String);
var
  P: String;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', P) then P := '';
  if Pos(';' + Lowercase(Dir) + ';', ';' + Lowercase(P) + ';') > 0 then Exit;
  if (P <> '') and (P[Length(P)] <> ';') then P := P + ';';
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', P + Dir);
end;

procedure RemoveFromPath(Dir: String);
var
  P: String;
  I: Integer;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', P) then Exit;
  I := Pos(';' + Lowercase(Dir) + ';', ';' + Lowercase(P) + ';');
  if I = 0 then Exit;
  Delete(P, I, Length(Dir) + 1);
  if (P <> '') and (P[Length(P)] = ';') then Delete(P, Length(P), 1);
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', P);
end;

var
  OldDir: String;

{ Where ASCII Glow is now, from setup or install.cmd; '' when it is not installed. }
function FindOldDir: String;
begin
  Result := '';
  if HasSetupInstall then
    RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\asciiglow_is1', 'InstallLocation', Result)
  else if FileExists(DefaultDir + '\asciiglow.scr') then
    Result := DefaultDir;
  Result := RemoveBackslashUnlessRoot(Result);
end;

function Moved: Boolean;
begin
  Result := (OldDir <> '') and (CompareText(OldDir, RemoveBackslashUnlessRoot(ExpandConstant('{app}'))) <> 0);
end;

{ Windows starts the copy that is about to be removed. }
function SaverIsOldCopy: Boolean;
var
  Saver, Old: String;
begin
  Old := OldDir + '\asciiglow.scr';
  Result := Moved and RegQueryStringValue(HKCU, 'Control Panel\Desktop', 'SCRNSAVE.EXE', Saver)
    and ((CompareText(Saver, Old) = 0) or (CompareText(Saver, GetShortName(Old)) = 0));
end;

{ Only our own files. Its uninstaller is not run: that would put the old settings back. }
procedure RemoveOldCopy;
begin
  DeleteFile(OldDir + '\asciiglow.exe');
  DeleteFile(OldDir + '\asciiglow.scr');
  DeleteFile(OldDir + '\asciiglow.scr.new');
  DeleteFile(OldDir + '\asciiglow.scr.old');
  DeleteFile(OldDir + '\asciiglow.exe.old');
  DeleteFile(OldDir + '\LICENSE');
  DeleteFile(OldDir + '\unins000.exe');
  DeleteFile(OldDir + '\unins000.dat');
  DeleteFile(OldDir + '\unins000.msg');
  RemoveDir(OldDir);
end;

{ Browse opens Windows' own folder window instead of Inno Setup's folder tree.
  The interfaces list every method up to the last one used, in Windows' order. }
const
  CLSID_FileOpenDialog = '{DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7}';
  IID_ShellItem = '{43826D1E-E718-42EE-BC55-A1E261C37BFE}';
  FOS_NOCHANGEDIR = $8;
  FOS_PICKFOLDERS = $20;
  FOS_FORCEFILESYSTEM = $40;
  FOS_PATHMUSTEXIST = $800;
  SIGDN_FILESYSPATH = $80058000;
  S_CANCELLED = $800704C7;

type
  IShellItem = interface(IUnknown)
    '{43826D1E-E718-42EE-BC55-A1E261C37BFE}'
    procedure BindToHandler;
    procedure GetParent;
    function GetDisplayName(Kind: DWORD; out Name: NativeInt): HRESULT;
  end;

  IFileDialog = interface(IUnknown)
    '{42F85136-DB7E-439C-85F1-E4075D135FC8}'
    function Show(Owner: HWND): HRESULT;
    procedure SetFileTypes;
    procedure SetFileTypeIndex;
    procedure GetFileTypeIndex;
    procedure Advise;
    procedure Unadvise;
    function SetOptions(Options: DWORD): HRESULT;
    procedure GetOptions;
    procedure SetDefaultFolder;
    function SetFolder(Item: IShellItem): HRESULT;
    procedure GetFolder;
    procedure GetCurrentSelection;
    procedure SetFileName;
    procedure GetFileName;
    function SetTitle(Title: String): HRESULT;
    procedure SetOkButtonLabel;
    procedure SetFileNameLabel;
    function GetResult(out Item: IShellItem): HRESULT;
  end;

function SHCreateItemFromParsingName(Path: String; Bind: NativeInt; var Iid: TGUID; out Item: IShellItem): HRESULT;
  external 'SHCreateItemFromParsingName@shell32.dll stdcall';
function lstrlenW(Text: NativeInt): Integer;
  external 'lstrlenW@kernel32.dll stdcall';
function lstrcpynW(Dest: String; Source: NativeInt; Max: Integer): NativeInt;
  external 'lstrcpynW@kernel32.dll stdcall';
procedure CoTaskMemFree(P: NativeInt);
  external 'CoTaskMemFree@ole32.dll stdcall';

{ The folder picked in Windows' folder window, '' when cancelled. Raises when it cannot open. }
function PickFolder(Start: String): String;
var
  Dialog: IFileDialog;
  Item: IShellItem;
  Iid: TGUID;
  Code: HRESULT;
  Name: NativeInt;
  Len: Integer;
begin
  Result := '';
  Dialog := IFileDialog(CreateComObject(StringToGuid(CLSID_FileOpenDialog)));
  OleCheck(Dialog.SetOptions(FOS_PICKFOLDERS or FOS_FORCEFILESYSTEM or FOS_PATHMUSTEXIST or FOS_NOCHANGEDIR));
  Dialog.SetTitle('Where should ASCII Glow be installed?');
  { Our own folder looks empty there, as only folders are shown. }
  if CompareText(ExtractFileName(Start), 'asciiglow') = 0 then Start := ExtractFileDir(Start);
  while not DirExists(Start) and (ExtractFileDir(Start) <> Start) do Start := ExtractFileDir(Start);
  Iid := StringToGuid(IID_ShellItem);
  if SHCreateItemFromParsingName(Start, 0, Iid, Item) = 0 then Dialog.SetFolder(Item);
  Code := Dialog.Show(WizardForm.Handle);
  if Code = HRESULT(S_CANCELLED) then Exit;
  OleCheck(Code);
  OleCheck(Dialog.GetResult(Item));
  OleCheck(Item.GetDisplayName(SIGDN_FILESYSPATH, Name));
  Len := lstrlenW(Name);
  SetLength(Result, Len + 1);
  lstrcpynW(Result, Name, Len + 1);
  SetLength(Result, Len);
  CoTaskMemFree(Name);
end;

var
  OldBrowse: TNotifyEvent;

procedure BrowseClick(Sender: TObject);
var
  Dir: String;
begin
  try
    Dir := PickFolder(WizardDirValue);
  except
    Log('folder window: ' + GetExceptionMessage);
    OldBrowse(Sender);
    Exit;
  end;
  if Dir = '' then Exit;
  { ASCII Glow gets a folder of its own in the one picked. }
  if CompareText(ExtractFileName(Dir), 'asciiglow') <> 0 then Dir := AddBackslash(Dir) + 'asciiglow';
  WizardForm.DirEdit.Text := Dir;
end;

procedure InitializeWizard;
begin
  OldDir := FindOldDir;
  OldBrowse := WizardForm.DirBrowseButton.OnClick;
  WizardForm.DirBrowseButton.OnClick := @BrowseClick;
  { Icon: same space above, below and to the right, instead of filling the corner. }
  with WizardForm.WizardSmallBitmapImage do begin
    Stretch := True;
    Height := WizardForm.MainPanel.ClientHeight - 2 * ScaleY(9);
    Width := Height;
    Top := ScaleY(9);
    Left := WizardForm.MainPanel.ClientWidth - Width - ScaleY(9);
  end;
  FfNote := TNewStaticText.Create(WizardForm);
  FfNote.Parent := WizardForm.SelectTasksPage;
  FfNote.Caption := 'ffmpeg is already installed, so videos will work.';
  FfNote.Top := WizardForm.TasksList.Top + ScaleY(40);
  FfNote.Left := WizardForm.TasksList.Left + ScaleX(4);
  FfNote.Visible := HasFfmpeg;
  if FfNote.Visible then WizardForm.TasksList.Height := ScaleY(32);
  Page := CreateDownloadPage('Downloading ffmpeg', 'ASCII Glow uses it to play videos.', nil);
  Page.ShowBaseNameInsteadOfUrl := True;
  Unpack := CreateExtractionPage('Unpacking ffmpeg', 'This takes a few seconds.', nil);
end;

{ A failed download never stops the install. }
procedure GetFfmpeg;
begin
  FfReady := False;
  try
    Page.Clear;
    Page.Add(FfUrl, 'ffmpeg.7z', FfHash);
    Page.Show;
    try Page.Download; finally Page.Hide; end;
    Unpack.Clear;
    Unpack.Add(ExpandConstant('{tmp}\ffmpeg.7z'), ExpandConstant('{tmp}\ff'), True);
    Unpack.Show;
    try Unpack.Extract; finally Unpack.Hide; end;
    FfReady := FileExists(ExpandConstant('{tmp}\ff\' + FfDir + '\bin\ffmpeg.exe'));
  except
    Log('ffmpeg: ' + GetExceptionMessage);
  end;
end;

function IsInside(Dir, Parent: String): Boolean;
begin
  Result := Pos(Lowercase(AddBackslash(Parent)), Lowercase(AddBackslash(Dir))) = 1;
end;

{ Setup never asks for admin rights, so the folder must be one the user can write to.
  Program Files is refused even when setup was started as admin: the updates in
  ASCII Glow Settings run as the normal user and would fail there. }
function CanWriteTo(Dir: String): Boolean;
var
  Test: String;
begin
  Result := False;
  if IsInside(Dir, ExpandConstant('{commonpf64}')) or IsInside(Dir, ExpandConstant('{commonpf32}')) or IsInside(Dir, ExpandConstant('{win}')) then Exit;
  while not DirExists(Dir) and (ExtractFileDir(Dir) <> Dir) do Dir := ExtractFileDir(Dir);
  { Creating a folder is what setup does first, and may be refused where files are not. }
  Test := AddBackslash(Dir) + 'asciiglow-write-test';
  Result := CreateDir(Test);
  if Result then begin
    Result := SaveStringToFile(Test + '\test.txt', 'test', False);
    DeleteFile(Test + '\test.txt');
    RemoveDir(Test);
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID = wpSelectDir) and not CanWriteTo(WizardDirValue) then begin
    SuppressibleMsgBox('ASCII Glow cannot be installed in this folder, because it needs admin rights:' + #13#10#13#10 + WizardDirValue + #13#10#13#10 +
      'Pick a folder of your own, or keep the one setup suggested.', mbError, MB_OK, IDOK);
    Result := False;
    Exit;
  end;
  if (CurPageID = wpSelectTasks) and WizardIsTaskSelected('ffmpeg') then GetFfmpeg;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
  Src: String;
begin
  if CurStep <> ssPostInstall then Exit;
  if FfReady then begin
    Src := ExpandConstant('{tmp}\ff\' + FfDir);
    FfReady := ForceDirectories(FfHome + '\bin')
      and CopyFile(Src + '\bin\ffmpeg.exe', FfHome + '\bin\ffmpeg.exe', False);
    CopyFile(Src + '\LICENSE', FfHome + '\LICENSE', False);
    if FfReady then begin
      AddToPath(FfHome + '\bin');
      SaveStringToFile(FfHome + '\installed-by-asciiglow.txt', 'ASCII Glow setup put ffmpeg here.', False);
    end;
  end;
  if WizardIsTaskSelected('saver') or SaverIsOldCopy then begin
    SaverFailed := not Exec(ExpandConstant('{app}\asciiglow.exe'), '--setup-apply', '', SW_HIDE, ewWaitUntilTerminated, Code);
    if not SaverFailed then begin
      Raised := Code = 10;
      SaverFailed := (Code <> 0) and (Code <> 10);
    end;
    Log(Format('setup-apply: code %d', [Code]));
  end;
  if Moved and not SaverIsOldCopy then RemoveOldCopy;
end;

procedure CurPageChanged(CurPageID: Integer);
var
  T: String;
begin
  if CurPageID = wpSelectTasks then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
  if CurPageID <> wpFinished then Exit;
  T := 'ASCII Glow is installed.' + #13#10#13#10 +
    'You can set when it starts in ASCII Glow Settings, on the Screensaver page. It is in the Start menu.';
  if Raised then
    T := T + #13#10#13#10 + 'Your display used to turn off before the screensaver could start, so setup made that time longer.';
  if SaverFailed then
    T := T + #13#10#13#10 + 'Windows'' screensaver settings could not be changed. Pick ASCII Glow in Windows'' own screensaver settings instead.';
  if WizardIsTaskSelected('ffmpeg') and not FfReady then
    T := T + #13#10#13#10 + 'ffmpeg could not be downloaded, so videos will not play yet. Pictures work. Run setup again to retry.';
  WizardForm.FinishedLabel.Caption := T;
  WizardForm.FinishedLabel.AutoSize := True;
  WizardForm.RunList.Top := WizardForm.FinishedLabel.Top + WizardForm.FinishedLabel.Height + ScaleY(12);
end;

{ Other programs may use ffmpeg by now: ask, and keep it unless the answer is yes. }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep <> usUninstall then Exit;
  CloseAsciiGlow;
  if not FileExists(FfHome + '\installed-by-asciiglow.txt') then Exit;
  if SuppressibleMsgBox('Remove ffmpeg too?' + #13#10#13#10 +
      'ASCII Glow''s setup installed it. Choose No if other programs use it.',
      mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then begin
    RemoveFromPath(FfHome + '\bin');
    DeleteFile(FfHome + '\bin\ffmpeg.exe');
    DeleteFile(FfHome + '\LICENSE');
    DeleteFile(FfHome + '\installed-by-asciiglow.txt');
    RemoveDir(FfHome + '\bin');
    RemoveDir(FfHome);
  end;
end;
