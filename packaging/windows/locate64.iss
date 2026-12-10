; Inno Setup script for the per-user Windows installer of the GUI.
; Built by scripts/build-windows-installer.sh (which passes the defines below).
;
;   iscc /DAppVersion=1.2.3 /DBinDir=<dir with locate64-gui.exe and locate64.exe>
;        /DOutputDir=<dir> packaging\windows\locate64.iss
;
; Installs under %LOCALAPPDATA%\Programs without admin rights, adds a
; Start-menu entry, registers locate64:// (locate64-gui --register-protocol) and
; offers the nightly Update schedule (locate64 schedule install). The
; uninstaller offers to remove both again.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef BinDir
  #error BinDir must name the directory holding locate64-gui.exe and locate64.exe
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

[Setup]
AppId={{6B2A0F0E-3D3C-4C55-9E55-4F0C5D2E7A64}
AppName=locate64
AppVersion={#AppVersion}
AppPublisher=locate64
DefaultDirName={autopf}\locate64
DefaultGroupName=locate64
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=locate64-gui-{#AppVersion}-x86_64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\locate64-gui.exe
SetupIconFile=..\icons\locate64.ico

[Files]
; The GUI starts Updates with the locate64 CLI found next to it (ADR-0012).
Source: "{#BinDir}\locate64-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\locate64.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\locate64"; Filename: "{app}\locate64-gui.exe"

[Tasks]
Name: "schedule"; Description: "Update my Indexes every night at 03:00 (locate64 schedule install)"; Flags: unchecked

[Run]
Filename: "{app}\locate64-gui.exe"; Parameters: "--register-protocol"; Flags: runhidden; StatusMsg: "Registering locate64:// links..."
Filename: "{app}\locate64.exe"; Parameters: "schedule install --daily 03:00"; Flags: runhidden; Tasks: schedule; StatusMsg: "Installing the nightly Update schedule..."
Filename: "{app}\locate64-gui.exe"; Description: "Start locate64"; Flags: postinstall nowait skipifsilent

[Code]
// Whether the uninstaller also removes the link registration and the schedule:
// asked in a normal run, given as /CLEANUP in a silent one.
function WantCleanup: Boolean;
var
  I: Integer;
begin
  if UninstallSilent then
  begin
    Result := False;
    for I := 1 to ParamCount do
      if CompareText(ParamStr(I), '/CLEANUP') = 0 then
        Result := True;
  end
  else
    Result := MsgBox('Also remove the locate64:// link registration and the nightly Update schedule?',
      mbConfirmation, MB_YESNO) = IDYES;
end;

// Runs one cleanup command and logs (to the uninstall log, /LOG) a failure to start or a non-zero exit.
procedure RunCleanup(const Exe, Params: String);
var
  Code: Integer;
begin
  if not Exec(Exe, Params, '', SW_HIDE, ewWaitUntilTerminated, Code) then
    Log(Format('cleanup: could not run %s %s', [Exe, Params]))
  else if Code <> 0 then
    Log(Format('cleanup: %s %s exited with %d', [Exe, Params, Code]));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  // Before the files go: the commands need the programs.
  if (CurUninstallStep = usUninstall) and WantCleanup then
  begin
    RunCleanup(ExpandConstant('{app}\locate64-gui.exe'), '--unregister-protocol');
    RunCleanup(ExpandConstant('{app}\locate64.exe'), 'schedule remove');
  end;
end;
