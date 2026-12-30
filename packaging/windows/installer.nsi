!include "MUI2.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "0.2.0"
!endif
!ifndef STAGING_DIR
  !define STAGING_DIR "dist\ascii-wall"
!endif
!ifndef OUTFILE
  !define OUTFILE "ascii-wall-setup.exe"
!endif

!define APP_NAME "ASCII Wall Studio"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AsciiWallStudio"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\ASCII Wall"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
RequestExecutionLevel user
Unicode true
SetCompressor /SOLID lzma

!define MUI_ABORTWARNING
!define MUI_ICON "${STAGING_DIR}\ascii-wall.ico"
!define MUI_UNICON "${STAGING_DIR}\ascii-wall.ico"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\ascii-wall-studio.exe"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Section "Install"
  SetOutPath "$INSTDIR"

  ; Stop any running background daemon cleanly before overwriting executables.
  ExecWait 'taskkill /IM ascii-wall.exe /F'
  ExecWait 'taskkill /IM ascii-wall-studio.exe /F'

  File "${STAGING_DIR}\ascii-wall-studio.exe"
  File "${STAGING_DIR}\ascii-wall.exe"
  File "${STAGING_DIR}\ffmpeg.exe"
  File "${STAGING_DIR}\ffprobe.exe"
  File "${STAGING_DIR}\ascii-wall.ico"
  File "${STAGING_DIR}\README.md"
  File "${STAGING_DIR}\LICENSE"

  SetOutPath "$INSTDIR\shaders"
  File "${STAGING_DIR}\shaders\ascii.wgsl"

  SetOutPath "$INSTDIR"
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\ascii-wall-studio.exe" "" "$INSTDIR\ascii-wall.ico" 0
  CreateShortcut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\Uninstall.exe" "" "$INSTDIR\ascii-wall.ico" 0
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\ascii-wall-studio.exe" "" "$INSTDIR\ascii-wall.ico" 0

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\ascii-wall.ico"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  ExecWait 'taskkill /IM ascii-wall.exe /F'
  ExecWait 'taskkill /IM ascii-wall-studio.exe /F'

  Delete "$DESKTOP\${APP_NAME}.lnk"
  RMDir /r "$SMPROGRAMS\${APP_NAME}"

  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "AsciiWall"

  RMDir /r "$INSTDIR"
SectionEnd
