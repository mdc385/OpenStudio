; OpenStudio — standard Windows installer / uninstaller (NSIS Modern UI 2, per-user, no admin).
;
; Build (from windows/installer or via build.ps1):
;   makensis.exe /DVERSION=1.9.0 /DVI_VERSION=1.9.0.0 ^
;       /DAPP_EXE=<abs path to OpenStudio.exe> /DOUT_FILE=<abs path to openstudio_installer.exe> ^
;       openstudio_installer.nsi
;
; Wizard pages: Welcome -> License agreement -> Components -> Install location -> Start Menu folder
;               -> Installing -> Finish (launch OpenStudio).
; Update: the app's Update button runs  openstudio_installer.exe /S /D=<app folder>  (keeps models/runtimes/data).
; Uninstall: uninstall.exe  (asks whether to keep downloaded models, runtime and settings).

Unicode true
ManifestDPIAware true

!include "MUI2.nsh"
!include "FileFunc.nsh"

!ifndef VERSION
  !define VERSION "1.9.0"
!endif
!ifndef VI_VERSION
  !define VI_VERSION "1.9.0.0"
!endif
!ifndef APP_EXE
  !define APP_EXE "..\..\dist\OpenStudio.exe"
!endif
!ifndef WORKER_PY
  !define WORKER_PY "..\sana_sprint_server.py"
!endif
!ifndef LICENSE_FILE
  !define LICENSE_FILE "..\..\LICENSE"
!endif
!ifndef ICON_FILE
  !define ICON_FILE "..\studio\assets\app_icon.ico"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "..\..\dist\openstudio_installer.exe"
!endif

!define APP_NAME "OpenStudio"
!define APP_EXE_NAME "OpenStudio.exe"
!define PUBLISHER "themdc (mdc385 · Xoventic)"
!define APP_URL "https://github.com/mdc385/OpenStudio"
!define APP_REG_KEY "Software\OpenStudio"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenStudio"

Name "${APP_NAME} ${VERSION}"
Caption "${APP_NAME} ${VERSION} Setup"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "${APP_REG_KEY}" "InstallDir"
RequestExecutionLevel user
BrandingText "${APP_NAME} ${VERSION}  ·  ${PUBLISHER}"
ShowInstDetails hide
ShowUninstDetails hide
SetCompressor /SOLID lzma

VIProductVersion "${VI_VERSION}"
VIAddVersionKey "ProductName" "${APP_NAME} Setup"
VIAddVersionKey "FileDescription" "${APP_NAME} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 ${PUBLISHER}"
VIAddVersionKey "Comments" "${APP_URL}"

; ---------------------------------------------------------------- Modern UI configuration
!define MUI_ABORTWARNING
!define MUI_ICON "${ICON_FILE}"
!define MUI_UNICON "${ICON_FILE}"
!define MUI_WELCOMEPAGE_TITLE "Welcome to the ${APP_NAME} ${VERSION} Setup Wizard"
!define MUI_WELCOMEPAGE_TEXT "This wizard will install ${APP_NAME} on your computer.$\r$\n$\r$\n${APP_NAME} is a local AI image studio for Windows. The app itself is small — the AI runtime and the models are downloaded later, inside the app, from the Runtimes & Models screen.$\r$\n$\r$\nNo administrator rights are needed: everything is installed in your own user folder.$\r$\n$\r$\nClick Next to continue."
!define MUI_DIRECTORYPAGE_TEXT_TOP "Choose the folder where ${APP_NAME} should be installed. If you already have ${APP_NAME} installed, its downloaded models, runtime and settings will be kept."
!define MUI_STARTMENUPAGE_REGISTRY_ROOT "HKCU"
!define MUI_STARTMENUPAGE_REGISTRY_KEY "${APP_REG_KEY}"
!define MUI_STARTMENUPAGE_REGISTRY_VALUENAME "StartMenuFolder"
!define MUI_STARTMENUPAGE_DEFAULTFOLDER "${APP_NAME}"
!define MUI_FINISHPAGE_TITLE "${APP_NAME} ${VERSION} has been installed"
!define MUI_FINISHPAGE_TEXT "${APP_NAME} is ready to use.$\r$\n$\r$\nThe first time you open it, go to Runtimes & Models to download the AI runtime and a model (or keep using the ones already installed)."
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE_NAME}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${APP_NAME}"
!define MUI_FINISHPAGE_LINK "${APP_NAME} on GitHub"
!define MUI_FINISHPAGE_LINK_LOCATION "${APP_URL}"
!define MUI_FINISHPAGE_NOREBOOTSUPPORT

!define MUI_COMPONENTSPAGE_SMALLDESC
!define MUI_INSTFILESPAGE_COLORS "F0F0F0 202020"

Var StartMenuFolder
Var UninstallMode

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${LICENSE_FILE}"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_STARTMENU Application $StartMenuFolder
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Arabic"

; ---------------------------------------------------------------- .onInit: running-app check
Function .onInit
  ; Silent (auto-update, started by OpenStudio itself): wait up to ~8 s for the app to exit,
  ; then close it if it is still there.
  IfSilent 0 not_silent
    StrCpy $0 0
  silent_wait:
    FindWindow $1 "" "Open Studio"
    IntCmp $1 0 silent_ready
    Sleep 500
    IntOp $0 $0 + 1
    IntCmp $0 16 silent_ready silent_wait silent_ready
    nsExec::Exec '"$SYSDIR\taskkill.exe" /IM OpenStudio.exe /F'
    Sleep 700
  silent_ready:
    Goto init_done

  ; Interactive install: classic "please close the app" prompt with retry.
  not_silent:
  check_closed:
    FindWindow $1 "" "Open Studio"
    IntCmp $1 0 init_done
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "${APP_NAME} is currently running.$\r$\n$\r$\nPlease close it, then click OK to continue (or Cancel to stop the installer)." IDOK check_closed
    Abort
  init_done:
FunctionEnd

; ---------------------------------------------------------------- sections
Section "${APP_NAME} (required)" SecCore
  SectionIn RO

  ; silent update: make sure the old app is really gone before overwriting its exe
  IfSilent 0 core_ready
    nsExec::Exec '"$SYSDIR\taskkill.exe" /IM OpenStudio.exe /F'
    Sleep 700
  core_ready:

  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "${APP_EXE}"
  File "${WORKER_PY}"

  ; keep models, runtime and data on upgrades / reinstalls; create them on fresh installs
  CreateDirectory "$INSTDIR\data"
  CreateDirectory "$INSTDIR\models"
  CreateDirectory "$INSTDIR\runtimes"
  ; generated images live here (Pictures\Library)
  CreateDirectory "$PROFILE\Pictures\Library"

  ; Windows uninstaller + Apps & Features entry
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${APP_REG_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE_NAME},0"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINST_KEY}" "URLInfoAbout" "${APP_URL}"
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"

  ; Start Menu folder
  !insertmacro MUI_STARTMENU_WRITE_BEGIN Application
    CreateDirectory "$SMPROGRAMS\$StartMenuFolder"
    CreateShortcut "$SMPROGRAMS\$StartMenuFolder\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE_NAME}" "" "$INSTDIR\${APP_EXE_NAME}" 0
    CreateShortcut "$SMPROGRAMS\$StartMenuFolder\Uninstall ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0
  !insertmacro MUI_STARTMENU_WRITE_END
SectionEnd

Section "Desktop shortcut" SecDesktop
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE_NAME}" "" "$INSTDIR\${APP_EXE_NAME}" 0
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} "The ${APP_NAME} application files (about 17 MB). AI runtime and models are downloaded later from inside the app."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Add an ${APP_NAME} shortcut to your desktop."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

; silent update = relaunch the freshly installed app; interactive installs use the Finish page checkbox
Function .onInstSuccess
  IfSilent 0 done
    Exec '"$INSTDIR\${APP_EXE_NAME}"'
  done:
FunctionEnd

; ---------------------------------------------------------------- uninstaller
Function un.onInit
  ; Clean everything except downloaded models / runtime by default (silent uninstalls keep them).
  StrCpy $UninstallMode "keep"
  IfSilent un_ready
  MessageBox MB_YESNOCANCEL|MB_ICONQUESTION "${APP_NAME} will be removed from your computer.$\r$\n$\r$\nYes — keep downloaded models, runtime and settings (recommended)$\r$\nNo — remove everything, including the downloaded models, runtime and settings$\r$\nCancel — do nothing" IDYES un_ready IDNO un_all
  Abort
  un_all:
    StrCpy $UninstallMode "all"
  un_ready:
FunctionEnd

Section "Uninstall"
  ; stop the app; when removing everything also stop the runtime processes living in the app folder
  nsExec::Exec '"$SYSDIR\taskkill.exe" /IM OpenStudio.exe /F'
  StrCmp $UninstallMode "all" 0 un_keep
    nsExec::Exec "powershell -NoProfile -Command $\"Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -like '$INSTDIR\runtimes\*' } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }$\""
    Sleep 900
  un_keep:

  ; shortcuts
  Delete "$DESKTOP\${APP_NAME}.lnk"
  !insertmacro MUI_STARTMENU_GETFOLDER Application $StartMenuFolder
  Delete "$SMPROGRAMS\$StartMenuFolder\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\$StartMenuFolder\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\$StartMenuFolder"

  ; app files (kept unless "remove everything": models, runtime, data\ = settings & prompt history)
  Delete "$INSTDIR\${APP_EXE_NAME}"
  Delete "$INSTDIR\sana_sprint_server.py"
  Delete "$INSTDIR\uninstall.exe"
  StrCmp $UninstallMode "all" 0 un_done
    RMDir /r "$INSTDIR\data"
    RMDir /r "$INSTDIR\models"
    RMDir /r "$INSTDIR\runtimes"
  un_done:
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "${APP_REG_KEY}"
SectionEnd
