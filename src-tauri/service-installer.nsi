; Separate SQL-host package: engine service only, no WebView2 or UI payload.
Unicode true
RequestExecutionLevel admin
ManifestDPIAware true
SetCompressor /SOLID lzma
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include nsDialogs.nsh
!include x64.nsh
Name "PBSGui Backup Service ${FULLVERSION}"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\PBSGui"
InstallDirRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui" "InstallLocation"
VIProductVersion "${PRODUCTVERSION}"
VIAddVersionKey "ProductName" "PBSGui Backup Service"
VIAddVersionKey "FileVersion" "${FULLVERSION}"
VIAddVersionKey "FileDescription" "PBSGui SQL-host backup service installer"
!ifdef UNINSTALLER_SIGN
!uninstfinalize '${UNINSTALLER_SIGN}'
!endif
Var Enrollment
Var Staging
Var EnrollmentInput
Var StagingInput
Var Arguments
Var Extra
Var BrowseButton
Var Wipe
Var WipeCheckbox
!insertmacro MUI_PAGE_WELCOME
Page custom ChooseEnrollment LeaveEnrollment
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "The backup service is installed. Complete enrollment and staging configuration from PBSGui Backup Services. No local web, desktop, CLI application or WebView2 was installed."
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
UninstPage custom un.ChooseWipe un.LeaveWipe
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
Function .onInit
 SetRegView 64
 SetShellVarContext all
 ReadRegStr $0 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui" "InstallLocation"
 ${If} $0 != ""
  StrCpy $INSTDIR $0
 ${EndIf}
 ${IfNot} ${RunningX64}
  MessageBox MB_ICONSTOP "This service requires 64-bit Windows."
  SetErrorLevel 1
  Quit
 ${EndIf}
 ${GetParameters} $Arguments
 ${GetOptions} $Arguments "/ENROLLMENT=" $Enrollment
 ${GetOptions} $Arguments "/STAGING=" $Staging
FunctionEnd
Function ChooseEnrollment
 !insertmacro MUI_HEADER_TEXT "Pair with PBSGui" "Download a private enrollment file from PBSGui Backup Services."
 nsDialogs::Create 1018
 Pop $0
 ${NSD_CreateLabel} 0 0 100% 24u "Enrollment file (optional for an existing enrolled service):"
 Pop $0
 ${NSD_CreateText} 0 28u 78% 14u "$Enrollment"
 Pop $EnrollmentInput
 ${NSD_CreateBrowseButton} 80% 28u 20% 14u "Browse..."
 Pop $BrowseButton
 ${NSD_OnClick} $BrowseButton BrowseEnrollment
 ${NSD_CreateLabel} 0 58u 100% 22u "New dedicated local staging folder (blank preserves the current/default folder):"
 Pop $0
 ${NSD_CreateText} 0 84u 100% 14u "$Staging"
 Pop $StagingInput
 ${NSD_CreateLabel} 0 112u 100% 36u "The SQL host connects outbound using pinned TLS. No inbound web listener or firewall rule is created. Configure SQL service write access from PBSGui after pairing."
 Pop $0
 nsDialogs::Show
FunctionEnd
Function BrowseEnrollment
 Pop $0
 nsDialogs::SelectFileDialog open "$Enrollment" "JSON enrollment (*.json)|*.json|"
 Pop $0
 ${If} $0 != ""
  ${NSD_SetText} $EnrollmentInput $0
 ${EndIf}
FunctionEnd
Function LeaveEnrollment
 ${NSD_GetText} $EnrollmentInput $Enrollment
 ${NSD_GetText} $StagingInput $Staging
FunctionEnd
Section Install
 InitPluginsDir
 SetOutPath "$PLUGINSDIR\payload"
 File "${PAYLOAD}\pbsgui-engine.exe"
 File "${PAYLOAD}\Install-PBSGui.ps1"
 File "${PAYLOAD}\PBSGui.Installer.psm1"
 File "${PAYLOAD}\Manage-PBSGui.ps1"
 File "${PAYLOAD}\PBSGui.Maintenance.psm1"
 File "${PAYLOAD}\SERVICE.md"
 File "${PAYLOAD}\LICENSE"
 StrCpy $Extra ""
 ${If} $Enrollment != ""
  StrCpy $Extra '$Extra -EnrollmentFile "$Enrollment"'
 ${EndIf}
 ${If} $Staging != ""
  StrCpy $Extra '$Extra -ServiceStagingDirectory "$Staging"'
 ${EndIf}
 nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\payload\Install-PBSGui.ps1" -Components Service -NonInteractive -InstallDirectory "$INSTDIR" $Extra'
 Pop $0
 ${If} $0 != 0
  SetErrorLevel 1
  Abort "Service installation failed. Review the details; existing settings were preserved."
 ${EndIf}
 WriteUninstaller "$INSTDIR\uninstall.exe"
 WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui" "DisplayName" "PBSGui Backup Service"
 WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui" "DisplayVersion" "${FULLVERSION}"
 WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui" "InstallLocation" "$INSTDIR"
 WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui" "Components" "Service"
 WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui" "UninstallString" '$\"$INSTDIR\uninstall.exe$\"'
 WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui" "QuietUninstallString" '$\"$INSTDIR\uninstall.exe$\" /S'
SectionEnd
Function un.onInit
 SetRegView 64
 SetShellVarContext all
 ${GetParameters} $Arguments
 StrCpy $Wipe 0
 ClearErrors
 ${GetOptions} $Arguments "/WIPE" $0
 ${IfNot} ${Errors}
  StrCpy $Wipe 1
 ${EndIf}
FunctionEnd
Function un.ChooseWipe
 !insertmacro MUI_HEADER_TEXT "Service removal" "Configuration and credentials are preserved unless you choose a full wipe."
 nsDialogs::Create 1018
 Pop $0
 ${NSD_CreateCheckbox} 0 20u 100% 36u "Permanently remove PBSGui configuration and its stored credentials (SQL databases, staged backup files and PBS snapshots are retained)"
 Pop $WipeCheckbox
 ${If} $Wipe == 1
  ${NSD_Check} $WipeCheckbox
 ${EndIf}
 nsDialogs::Show
FunctionEnd
Function un.LeaveWipe
 ${NSD_GetState} $WipeCheckbox $Wipe
FunctionEnd
Section Uninstall
 StrCpy $Extra ""
 ${If} $Wipe == 1
  StrCpy $Extra "-Wipe"
 ${EndIf}
 nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\Install-PBSGui.ps1" -Uninstall -FromUninstaller -InstallDirectory "$INSTDIR" $Extra'
 Pop $0
 ${If} $0 != 0
  SetErrorLevel 1
  Abort "Service removal reported a problem. Settings and staged backup files were preserved."
 ${EndIf}
 Delete "$INSTDIR\uninstall.exe"
 DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\pbsgui"
 RMDir "$INSTDIR"
SectionEnd
