; PBSGui component installer. Tauri supplies paths/signing and builds the desktop binary.
; Service and file operations are shared with the console installer.
Unicode true
ManifestDPIAware true
RequestExecutionLevel admin
SetCompressor /SOLID lzma
!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include nsDialogs.nsh
!include x64.nsh
!define PRODUCT "{{product_name}}"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
Name "${PRODUCT}"
OutFile "{{out_file}}"
InstallDir "$PROGRAMFILES64\PBSGui"
InstallDirRegKey HKLM "${UNINSTKEY}" "InstallLocation"
VIProductVersion "{{version_with_build}}"
VIAddVersionKey "ProductName" "PBSGui"
VIAddVersionKey "FileDescription" "PBSGui component installer"
VIAddVersionKey "FileVersion" "{{version}}"
{{#if installer_icon}}
Icon "{{installer_icon}}"
{{/if}}
{{#if uninstaller_sign_cmd}}
!uninstfinalize '{{uninstaller_sign_cmd}}'
{{/if}}
Var Components
Var Arguments
Var Selection
Var DesktopRadio
Var WebRadio
Var CliRadio
Var AllRadio
Var ServiceRadio
Var Core
Var PathCheckbox
Var FirewallCheckbox
Var AddPath
Var OpenFirewall
Var ExtraOptions
Var WinRMCheckbox
Var EnableWinRM
Var Operation
Var InstallRadio
Var RemoveRadio
Var WipeCheckbox
Var WipeState
Var Outcome
!insertmacro MUI_PAGE_WELCOME
Page custom ChooseOperation LeaveOperation
Page custom ChooseComponents LeaveComponents
Page custom ChooseOptions LeaveOptions
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipInstallPages
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "$Outcome"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
UninstPage custom un.ChooseWipe un.LeaveWipe
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  SetRegView 64
  SetShellVarContext all
  StrCpy $Operation "Install"
  StrCpy $WipeState 0
  StrCpy $EnableWinRM 0
  StrCpy $Outcome "The selected interfaces and shared engine are installed. For new web setup, run PBSGui - Configure Web. Existing jobs, credentials and encryption keys are preserved."
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "This package requires 64-bit Windows."
    SetErrorLevel 1
    Quit
  ${EndIf}
  ReadRegStr $Core HKLM "SOFTWARE\Microsoft\Windows NT\CurrentVersion" "InstallationType"
  ReadRegStr $Components HKLM "${UNINSTKEY}" "Components"
  ${If} $Components == ""
    StrCpy $Components "All"
    ${If} $Core == "Server Core"
      StrCpy $Components "Web"
    ${EndIf}
  ${EndIf}
  ${GetParameters} $Arguments
  ClearErrors
  ${GetOptions} $Arguments "/UNINSTALL" $0
  ${IfNot} ${Errors}
    StrCpy $Operation "Uninstall"
  ${EndIf}
  ClearErrors
  ${GetOptions} $Arguments "/WIPE" $0
  ${IfNot} ${Errors}
    ${If} $Operation != "Uninstall"
      MessageBox MB_ICONSTOP "/WIPE requires /UNINSTALL."
      SetErrorLevel 1
      Quit
    ${EndIf}
    StrCpy $WipeState 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $Arguments "/ENABLEWINRM" $0
  ${IfNot} ${Errors}
    StrCpy $EnableWinRM 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $Arguments "/COMPONENTS=" $Selection
  ${IfNot} ${Errors}
    StrCpy $Components $Selection
  ${EndIf}
  ${If} $Operation != "Uninstall"
    Call ValidateComponents
  ${EndIf}
  StrCpy $AddPath 0
  StrCpy $OpenFirewall 0
  ClearErrors
  ${GetOptions} $Arguments "/ADDTOPATH" $0
  ${IfNot} ${Errors}
    StrCpy $AddPath 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $Arguments "/OPENFIREWALL" $0
  ${IfNot} ${Errors}
    StrCpy $OpenFirewall 1
  ${EndIf}
FunctionEnd

Function ChooseOperation
  !insertmacro MUI_HEADER_TEXT "Local installation and maintenance" "All application changes run on this computer; WinRM is optional."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 0 12u 100% 20u "Install or upgrade PBSGui"
  Pop $InstallRadio
  ${NSD_CreateRadioButton} 0 40u 100% 20u "Uninstall PBSGui, its services and application firewall rules"
  Pop $RemoveRadio
  ${NSD_CreateCheckbox} 0 72u 100% 32u "For uninstall: permanently wipe configuration, credentials and encryption keys"
  Pop $WipeCheckbox
  ${If} $Operation == "Uninstall"
    ${NSD_Check} $RemoveRadio
  ${Else}
    ${NSD_Check} $InstallRadio
  ${EndIf}
  ${If} $WipeState == 1
    ${NSD_Check} $WipeCheckbox
  ${EndIf}
  ${NSD_CreateLabel} 0 112u 100% 36u "Full wipe destroys local backup encryption keys. Windows WinRM and WebView2 are shared components and are retained."
  Pop $0
  nsDialogs::Show
FunctionEnd
Function LeaveOperation
  ${NSD_GetState} $RemoveRadio $0
  StrCpy $Operation "Install"
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Operation "Uninstall"
  ${EndIf}
  ${NSD_GetState} $WipeCheckbox $WipeState
  ${If} $Operation == "Install"
    StrCpy $WipeState 0
  ${EndIf}
FunctionEnd
Function SkipInstallPages
  ${If} $Operation == "Uninstall"
    Abort
  ${EndIf}
FunctionEnd

Function ChooseOptions
  Call SkipInstallPages
  !insertmacro MUI_HEADER_TEXT "Optional setup" "Choose whether to update PATH or allow incoming web connections."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateCheckbox} 0 16u 100% 24u "Add PBSGui to the system PATH (available in new terminals)"
  Pop $PathCheckbox
  ${NSD_CreateCheckbox} 0 52u 100% 32u "Allow incoming web access through Windows Firewall (Domain/Private networks, local subnet only)"
  Pop $FirewallCheckbox
  ${If} $AddPath == 1
    ${NSD_Check} $PathCheckbox
  ${EndIf}
  ${If} $OpenFirewall == 1
    ${NSD_Check} $FirewallCheckbox
  ${EndIf}
  ${If} $Components != "Web"
  ${AndIf} $Components != "All"
    EnableWindow $FirewallCheckbox 0
    ${NSD_Uncheck} $FirewallCheckbox
  ${EndIf}
  ${NSD_CreateCheckbox} 0 94u 100% 26u "Enable Windows PowerShell remoting (WinRM) for remote administration"
  Pop $WinRMCheckbox
  ${If} $EnableWinRM == 1
    ${NSD_Check} $WinRMCheckbox
  ${EndIf}
  ${NSD_CreateLabel} 0 126u 100% 26u "Optional WinRM uses a removable PBSGui TCP 5985 rule (Domain/Private, local subnet). Verify client authentication separately."
  Pop $0
  nsDialogs::Show
FunctionEnd
Function LeaveOptions
  ${NSD_GetState} $PathCheckbox $AddPath
  ${NSD_GetState} $FirewallCheckbox $OpenFirewall
  ${NSD_GetState} $WinRMCheckbox $EnableWinRM
FunctionEnd

Function ValidateComponents
  ${If} $Components != "Desktop"
  ${AndIf} $Components != "Web"
  ${AndIf} $Components != "Cli"
  ${AndIf} $Components != "All"
  ${AndIf} $Components != "Service"
    MessageBox MB_ICONSTOP "/COMPONENTS must be Service, Desktop, Web, Cli or All." /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
  ${If} $Core == "Server Core"
    ${If} $Components == "Desktop"
    ${OrIf} $Components == "All"
      MessageBox MB_ICONSTOP "Desktop requires Windows Desktop Experience. Choose Web or Cli on Server Core." /SD IDOK
      SetErrorLevel 1
      Quit
    ${EndIf}
  ${EndIf}
FunctionEnd

Function ChooseComponents
  Call SkipInstallPages
  !insertmacro MUI_HEADER_TEXT "Choose what to install" "Install management interfaces here, or only the backup service on a SQL host."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 0 12u 100% 18u "Original desktop (requires Desktop Experience and WebView2)"
  Pop $DesktopRadio
  ${NSD_CreateRadioButton} 0 38u 100% 18u "Web interface and console configuration"
  Pop $WebRadio
  ${NSD_CreateRadioButton} 0 64u 100% 18u "CLI (interactive menus and scripting)"
  Pop $CliRadio
  ${NSD_CreateRadioButton} 0 90u 100% 18u "All three interfaces"
  Pop $AllRadio
  ${NSD_CreateRadioButton} 0 116u 100% 18u "Backup service only (SQL host; managed remotely from PBSGui)"
  Pop $ServiceRadio
  ${If} $Core == "Server Core"
    EnableWindow $DesktopRadio 0
    EnableWindow $AllRadio 0
  ${EndIf}
  ${If} $Components == "Desktop"
    ${NSD_Check} $DesktopRadio
  ${ElseIf} $Components == "Web"
    ${NSD_Check} $WebRadio
  ${ElseIf} $Components == "Cli"
    ${NSD_Check} $CliRadio
  ${ElseIf} $Components == "Service"
    ${NSD_Check} $ServiceRadio
  ${Else}
    ${NSD_Check} $AllRadio
  ${EndIf}
  nsDialogs::Show
FunctionEnd
Function LeaveComponents
  ${NSD_GetState} $DesktopRadio $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Components "Desktop"
  ${EndIf}
  ${NSD_GetState} $WebRadio $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Components "Web"
  ${EndIf}
  ${NSD_GetState} $CliRadio $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Components "Cli"
  ${EndIf}
  ${NSD_GetState} $AllRadio $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Components "All"
  ${EndIf}
  ${NSD_GetState} $ServiceRadio $0
  ${If} $0 == ${BST_CHECKED}
    StrCpy $Components "Service"
  ${EndIf}
  Call ValidateComponents
FunctionEnd

Section Install
  StrCpy $ExtraOptions ""
  ${If} $AddPath == 1
    StrCpy $ExtraOptions "$ExtraOptions -AddToPath"
  ${EndIf}
  ${If} $OpenFirewall == 1
    StrCpy $ExtraOptions "$ExtraOptions -OpenFirewall"
  ${EndIf}
  ${If} $EnableWinRM == 1
    StrCpy $ExtraOptions "$ExtraOptions -EnableWinRM"
  ${EndIf}
  InitPluginsDir
  SetOutPath "$PLUGINSDIR\payload"
  File "/oname=pbsgui.exe" "{{main_binary_path}}"
  {{#each binaries}}
  File "/oname={{this}}" "{{no-escape @key}}"
  {{/each}}
  {{#each resources}}
  ${GetParent} "$PLUGINSDIR\payload\{{this.[1]}}" $0
  CreateDirectory "$0"
  File "/oname={{this.[1]}}" "{{no-escape @key}}"
  {{/each}}
  ${If} $Operation == "Uninstall"
    StrCpy $ExtraOptions ""
    ${If} $WipeState == 1
      StrCpy $ExtraOptions "-Wipe"
    ${EndIf}
    nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\payload\Install-PBSGui.ps1" -Uninstall -InstallDirectory "$INSTDIR" $ExtraOptions'
    Pop $0
    ${If} $0 != 0
      SetErrorLevel 1
      Abort "Removal incomplete. Review the details above."
    ${EndIf}
    StrCpy $Outcome "PBSGui applications, services and application firewall rules removed. Any full-wipe credential limitations are listed in the installation log. Shared Windows remoting remains enabled if previously configured."
    Goto install_done
  ${EndIf}
  ; Only desktop selections install WebView2. Web/CLI never need it.
  ${If} $Components == "Desktop"
  ${OrIf} $Components == "All"
    ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $0 == ""
      ReadRegStr $0 HKCU "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${EndIf}
    ${If} $0 == ""
    ${OrIf} $0 == "0.0.0.0"
      !if "{{install_webview2_mode}}" == "offlineInstaller"
        File "/oname=$PLUGINSDIR\webview-setup.exe" "{{webview2_installer_path}}"
      !else if "{{install_webview2_mode}}" == "embedBootstrapper"
        File "/oname=$PLUGINSDIR\webview-setup.exe" "{{webview2_bootstrapper_path}}"
      !else
        NSISdl::download "https://go.microsoft.com/fwlink/p/?LinkId=2124703" "$PLUGINSDIR\webview-setup.exe"
        Pop $0
        ${If} $0 != "success"
          SetErrorLevel 1
          Abort "Unable to download WebView2. Use the offline installer."
        ${EndIf}
      !endif
      nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\payload\Verify-WebViewInstaller.ps1" -Path "$PLUGINSDIR\webview-setup.exe"'
      Pop $0
      ${If} $0 != 0
        SetErrorLevel 1
        Abort "WebView2 installer signature verification failed."
      ${EndIf}
      ExecWait '"$PLUGINSDIR\webview-setup.exe" /silent /install' $0
      ${If} $0 != 0
      ${AndIf} $0 != 3010
        SetErrorLevel 1
        Abort "WebView2 installation failed."
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ; No access key is generated in an installer log. New web setup is completed
  ; explicitly using the installed console / Start menu shortcut.
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$PLUGINSDIR\payload\Install-PBSGui.ps1" -Components $Components -NonInteractive -InstallDirectory "$INSTDIR" $ExtraOptions'
  Pop $0
  ${If} $0 != 0
    SetErrorLevel 1
    Abort "Installation failed. Review the details above; configuration has been preserved."
  ${EndIf}
  SetOutPath $INSTDIR
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKLM "${UNINSTKEY}" "DisplayName" "PBSGui"
  WriteRegStr HKLM "${UNINSTKEY}" "DisplayVersion" "{{version}}"
  WriteRegStr HKLM "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${UNINSTKEY}" "Components" "$Components"
  WriteRegStr HKLM "${UNINSTKEY}" "UninstallString" '$\"$INSTDIR\uninstall.exe$\"'
  WriteRegStr HKLM "${UNINSTKEY}" "QuietUninstallString" '$\"$INSTDIR\uninstall.exe$\" /S'
  WriteRegDWORD HKLM "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKLM "${UNINSTKEY}" "NoRepair" 1
  ; Existing unselected interfaces are retained during an additive install.
  CreateDirectory "$SMPROGRAMS\PBSGui"
  IfFileExists "$INSTDIR\pbsgui.exe" 0 +2
    CreateShortcut "$SMPROGRAMS\PBSGui\PBSGui - Desktop.lnk" "$INSTDIR\pbsgui.exe"
  IfFileExists "$INSTDIR\pbsgui-cli.exe" 0 +2
    CreateShortcut "$SMPROGRAMS\PBSGui\PBSGui - CLI.lnk" "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" '-NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\Install-PBSGui.ps1" -LaunchInterface Cli -InstallDirectory "$INSTDIR"'
  IfFileExists "$INSTDIR\pbsgui-config.exe" 0 +2
    CreateShortcut "$SMPROGRAMS\PBSGui\PBSGui - Configure Web.lnk" "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" '-NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\Install-PBSGui.ps1" -LaunchInterface Web -InstallDirectory "$INSTDIR"'
  install_done:
SectionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext all
  StrCpy $WipeState 0
  ${GetParameters} $Arguments
  ClearErrors
  ${GetOptions} $Arguments "/WIPE" $0
  ${IfNot} ${Errors}
    StrCpy $WipeState 1
  ${EndIf}
FunctionEnd
Function un.ChooseWipe
  !insertmacro MUI_HEADER_TEXT "Uninstall options" "Application firewall rules are removed with PBSGui."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateCheckbox} 0 20u 100% 48u "Permanently wipe PBSGui configuration, stored credentials and encryption keys"
  Pop $WipeCheckbox
  ${If} $WipeState == 1
    ${NSD_Check} $WipeCheckbox
  ${EndIf}
  ${NSD_CreateLabel} 0 82u 100% 56u "Leave unchecked to retain settings and keys for reinstallation. Other Windows user accounts may require their own credential cleanup; the log reports that limitation. Shared WinRM and WebView2 remain installed."
  Pop $0
  nsDialogs::Show
FunctionEnd
Function un.LeaveWipe
  ${NSD_GetState} $WipeCheckbox $WipeState
FunctionEnd
Section Uninstall
  StrCpy $ExtraOptions ""
  ${If} $WipeState == 1
    StrCpy $ExtraOptions "-Wipe"
  ${EndIf}
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\Install-PBSGui.ps1" -Uninstall -FromUninstaller -InstallDirectory "$INSTDIR" $ExtraOptions'
  Pop $0
  ${If} $0 != 0
    SetErrorLevel 1
    Abort "Removal incomplete. Review the details above; some removal steps may already have completed."
  ${EndIf}
  Delete "$INSTDIR\pbsgui.exe"
  Delete "$INSTDIR\pbsgui-engine.exe"
  Delete "$INSTDIR\pbsgui-engine-x86_64-pc-windows-msvc.exe"
  Delete "$INSTDIR\pbsgui-web.exe"
  Delete "$INSTDIR\pbsgui-config.exe"
  Delete "$INSTDIR\pbsgui-cli.exe"
  Delete "$INSTDIR\Install-PBSGui.ps1"
  Delete "$INSTDIR\PBSGui.Installer.psm1"
  Delete "$INSTDIR\Manage-PBSGui.ps1"
  Delete "$INSTDIR\PBSGui.Maintenance.psm1"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\INSTALLATION.md"
  Delete "$INSTDIR\SECURITY-VALIDATION.md"
  Delete "$INSTDIR\SERVER-CORE.md"
  Delete "$INSTDIR\CLI.md"
  Delete "$INSTDIR\LOCAL-ACCOUNTS.md"
  Delete "$INSTDIR\SQL-CREDENTIALS.md"
  Delete "$INSTDIR\CONFIGURATION-BACKUP.md"
  Delete "$INSTDIR\UPDATES.md"
  Delete "$INSTDIR\SERVICE.md"
  Delete "$INSTDIR\New-PBSGuiSqlCredentialScript.ps1"
  Delete "$INSTDIR\sql-metadata\metadata-state.sql"
  Delete "$INSTDIR\sql-metadata\metadata-backup.sql"
  Delete "$INSTDIR\sql-metadata\metadata-topology.sql"
  RMDir "$INSTDIR\sql-metadata"
  Delete "$INSTDIR\install-options.json"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$SMPROGRAMS\PBSGui\PBSGui - Desktop.lnk"
  Delete "$SMPROGRAMS\PBSGui\PBSGui - CLI.lnk"
  Delete "$SMPROGRAMS\PBSGui\PBSGui - Configure Web.lnk"
  ; Original Tauri shortcut names.
  Delete "$SMPROGRAMS\{{product_name}}.lnk"
  Delete "$DESKTOP\{{product_name}}.lnk"
  RMDir "$SMPROGRAMS\PBSGui"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "${UNINSTKEY}"
SectionEnd
