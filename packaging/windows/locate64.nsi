; NSIS script for the per-user Windows installer of the GUI.
; Built by scripts/build-windows-installer.sh (which passes the defines below).
;
;   makensis -DAppVersion=1.2.3 -DBinDir=<dir with locate64-gui.exe and locate64.exe>
;            -DOutputDir=<dir> packaging/windows/locate64.nsi
;
; Installs under %LOCALAPPDATA%\Programs without admin rights, adds a
; Start-menu entry, registers locate64:// (locate64-gui --register-protocol) and
; offers the nightly Update schedule (locate64 schedule install). The
; uninstaller offers to remove both again.
;
; Silent use:
;   setup.exe /S [/SCHEDULE] /D=<dir>     (/D= must be the last argument, unquoted)
;   <dir>\uninstall.exe /S [/CLEANUP]     (returns at once unless given _?=<dir>)
;
; An installation made by the earlier Inno Setup installer is uninstalled first
; (without its cleanup option, so the registrations stay), so there is only one
; "locate64" entry in Apps & features afterwards. It is replaced in its folder.
; Installing over an NSIS installation reuses its folder (InstallLocation).
;
; A failing registration or cleanup command is shown in the details list and
; appended to %TEMP%\locate64-setup.log (shared by installer and uninstaller),
; and the installer or uninstaller carries on.
; locate64 should be closed before an upgrade or uninstall (no file-in-use
; handling here).

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user
ManifestDPIAware true

!ifndef AppVersion
  !define AppVersion "0.0.0"
!endif
!ifndef BinDir
  !error "BinDir must name the directory holding locate64-gui.exe and locate64.exe"
!endif
!ifndef OutputDir
  !define OutputDir "."
!endif

!define AppName "locate64"
!define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\locate64"
; The uninstall key of the Inno Setup installer this one replaces (its AppId, plus "_is1").
!define InnoUninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\{6B2A0F0E-3D3C-4C55-9E55-4F0C5D2E7A64}_is1"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

Name "${AppName}"
OutFile "${OutputDir}/locate64-gui-${AppVersion}-x86_64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\locate64"
; An installed copy is replaced in place (/D= still overrides).
InstallDirRegKey HKCU "${UninstallKey}" "InstallLocation"

!define MUI_ICON "${__FILEDIR__}/../icons/locate64.ico"
!define MUI_UNICON "${__FILEDIR__}/../icons/locate64.ico"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start locate64"
!define MUI_FINISHPAGE_RUN_FUNCTION StartLocate64
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

!insertmacro GetOptions
!insertmacro un.GetOptions

; Runs one command hidden; logs a failure to start or a non-zero exit (to the
; details list and to $TEMP\locate64-setup.log) and carries on.
!macro RunLogged Prefix Exe Params
  nsExec::Exec '"${Exe}" ${Params}'
  Pop $0
  ${If} $0 != 0
    DetailPrint "${Prefix}: ${Exe} ${Params} gave $0"
    FileOpen $1 "$TEMP\locate64-setup.log" a
    FileSeek $1 0 END
    FileWrite $1 "${Prefix}: ${Exe} ${Params} gave $0$\r$\n"
    FileClose $1
  ${EndIf}
!macroend

; Removes an Inno Setup installation, keeping its registrations (no /CLEANUP).
Section "-RemoveInno"
  SetRegView 64
  ReadRegStr $0 HKCU "${InnoUninstallKey}" "UninstallString"
  ${If} $0 != ""
    DetailPrint "Removing the earlier installation..."
    ReadRegStr $3 HKCU "${InnoUninstallKey}" "InstallLocation"
    ; Drop a trailing backslash, so $3\unins000.exe is the uninstaller.
    StrCpy $4 $3 "" -1
    ${If} $4 == "\"
      StrCpy $3 $3 -1
    ${EndIf}
    ExecWait '$0 /VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
    ; Its uninstaller copies itself away and may return before it is done:
    ; wait for its key and its unins000.exe to go (at most 60 s).
    StrCpy $1 0
    ${Do}
      ReadRegStr $2 HKCU "${InnoUninstallKey}" "UninstallString"
      ${If} $2 == ""
      ${AndIfNot} ${FileExists} "$3\unins000.exe"
        ${Break}
      ${EndIf}
      ${If} $1 >= 240
        MessageBox MB_OK|MB_ICONSTOP "The earlier locate64 installation could not be removed. Uninstall it from Apps & features, then run this installer again." /SD IDOK
        Abort
      ${EndIf}
      Sleep 250
      IntOp $1 $1 + 1
    ${Loop}
  ${EndIf}
SectionEnd

Section "locate64" SecMain
  SectionIn RO
  SetRegView 64
  SetOutPath "$INSTDIR"
  ; The GUI starts Updates with the locate64 CLI found next to it (ADR-0012).
  File "${BinDir}/locate64-gui.exe"
  File "${BinDir}/locate64.exe"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateShortcut "$SMPROGRAMS\locate64.lnk" "$INSTDIR\locate64-gui.exe"

  WriteRegStr HKCU "${UninstallKey}" "DisplayName" "locate64"
  WriteRegStr HKCU "${UninstallKey}" "DisplayVersion" "${AppVersion}"
  WriteRegStr HKCU "${UninstallKey}" "Publisher" "locate64"
  WriteRegStr HKCU "${UninstallKey}" "DisplayIcon" "$INSTDIR\locate64-gui.exe"
  WriteRegStr HKCU "${UninstallKey}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UninstallKey}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UninstallKey}" "InstallLocation" "$INSTDIR"
  WriteRegDWORD HKCU "${UninstallKey}" "NoModify" 1
  WriteRegDWORD HKCU "${UninstallKey}" "NoRepair" 1

  DetailPrint "Registering locate64:// links..."
  !insertmacro RunLogged "setup" "$INSTDIR\locate64-gui.exe" "--register-protocol"
SectionEnd

Section /o "Update my Indexes every night at 03:00 (locate64 schedule install)" SecSchedule
  DetailPrint "Installing the nightly Update schedule..."
  !insertmacro RunLogged "setup" "$INSTDIR\locate64.exe" "schedule install --daily 03:00"
SectionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "locate64 needs 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  ; An Inno Setup installation (read only here; it is removed when the install
  ; starts, so cancelling the wizard changes nothing). Install into its folder
  ; unless this is an NSIS installation or /D= named a non-default folder, so a
  ; schedule that names the programs there stays valid.
  ReadRegStr $0 HKCU "${InnoUninstallKey}" "InstallLocation"
  ${If} $0 != ""
    ${If} $INSTDIR == "$LOCALAPPDATA\Programs\locate64"
      StrCpy $1 $0 "" -1
      ${If} $1 == "\"
        StrCpy $0 $0 -1
      ${EndIf}
      StrCpy $INSTDIR $0
    ${EndIf}
  ${EndIf}
  ; Silent installs choose the schedule with /SCHEDULE (there is no task list).
  ClearErrors
  ${GetOptions} $CMDLINE "/SCHEDULE" $0
  ${IfNot} ${Errors}
    SectionSetFlags ${SecSchedule} ${SF_SELECTED}
  ${EndIf}
FunctionEnd

Function StartLocate64
  Exec '"$INSTDIR\locate64-gui.exe"'
FunctionEnd

; Whether the uninstaller also removes the link registration and the schedule:
; asked in a normal run, given as /CLEANUP in a silent one.
Function un.WantCleanup
  ${If} ${Silent}
    ClearErrors
    ${un.GetOptions} $CMDLINE "/CLEANUP" $0
    ${If} ${Errors}
      Push 0
    ${Else}
      Push 1
    ${EndIf}
  ${Else}
    MessageBox MB_YESNO|MB_ICONQUESTION "Also remove the locate64:// link registration and the nightly Update schedule?" IDYES yes
    Push 0
    Return
    yes:
    Push 1
  ${EndIf}
FunctionEnd

Section "Uninstall"
  SetRegView 64
  ; Before the files go: the commands need the programs.
  Call un.WantCleanup
  Pop $2
  ${If} $2 == 1
    !insertmacro RunLogged "cleanup" "$INSTDIR\locate64-gui.exe" "--unregister-protocol"
    !insertmacro RunLogged "cleanup" "$INSTDIR\locate64.exe" "schedule remove"
  ${EndIf}

  Delete "$INSTDIR\locate64-gui.exe"
  Delete "$INSTDIR\locate64.exe"
  Delete "$SMPROGRAMS\locate64.lnk"
  DeleteRegKey HKCU "${UninstallKey}"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
