; Lilith 2.0 (native) per-user installer. Side by side with 1.0.x: its own folder, shortcuts and uninstall key.
; makensis -DVERSION=2.0.0-alpha.0 -DEXE=<lilith-rs.exe> -DHOOK=<lilith-hook.exe> -DOUT=<setup.exe> installer/lilith-rs.nsi
; A GitHub release must name it "Lilith.2.Setup.<version>.exe" (with SHA256SUMS.txt) for update.ps1 to find it.
!include "MUI2.nsh"

!ifndef VERSION
  !define VERSION "2.0.0-alpha.0"
!endif
!define ROOT ".."
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\Lilith2"

Name "Lilith ${VERSION}"
OutFile "${OUT}"
Unicode true
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\Lilith 2"
InstallDirRegKey HKCU "${UNINST}" "InstallLocation"
SetCompressor /SOLID lzma

!define MUI_ICON "${ROOT}\lilith-pet\build\icon.ico"
!define MUI_UNICON "${ROOT}\lilith-pet\build\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\Lilith2.exe"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Lilith"
  SetOutPath "$INSTDIR"
  ; a running Lilith 2 holds the exe (1.0.x is Lilith.exe and is left alone)
  nsExec::Exec 'taskkill /IM Lilith2.exe /F'
  File /oname=Lilith2.exe "${EXE}"
  ; Claude Code hook (tray -> Settings -> Claude hook points ~/.claude/settings.json here)
  File "${HOOK}"
  File "${ROOT}\lilith-pet\build\icon.ico"
  File "${ROOT}\THIRD_PARTY_NOTICES.md"
  ; tray -> Check for updates: the latest stable GitHub release, SHA-256 checked, installed silently
  File "update.ps1"
  ; first run reads her files from the player's own game copy (extract_lilith.py, Python 3, once)
  SetOutPath "$INSTDIR\extract"
  File "${ROOT}\extract_lilith.py"
  File "${ROOT}\lilith_text.py"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall Lilith 2.exe"
  CreateShortcut "$SMPROGRAMS\Lilith 2.lnk" "$INSTDIR\Lilith2.exe" "" "$INSTDIR\icon.ico"
  CreateShortcut "$DESKTOP\Lilith 2.lnk" "$INSTDIR\Lilith2.exe" "" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "Lilith 2"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "Lilith Desktop"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\Uninstall Lilith 2.exe"'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
SectionEnd

; Keeps %LOCALAPPDATA%\LilithRust (settings, your day, log) and ~/LilithRip (deleteAppDataOnUninstall=false).
Section "Uninstall"
  nsExec::Exec 'taskkill /IM Lilith2.exe /F'
  ExecWait '"$INSTDIR\Lilith2.exe" --unhook'   ; only removes Claude's hook if it points at this install
  Delete "$INSTDIR\lilith-hook.exe"
  Delete "$INSTDIR\Lilith2.exe"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
  Delete "$INSTDIR\update.ps1"
  RMDir /r "$INSTDIR\extract"
  Delete "$INSTDIR\Uninstall Lilith 2.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Lilith 2.lnk"
  Delete "$DESKTOP\Lilith 2.lnk"
  DeleteRegKey HKCU "${UNINST}"
SectionEnd
