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
Var Core
Var PathCheckbox
Var FirewallCheckbox
Var AddPath
Var OpenFirewall
Var ExtraOptions
!insertmacro MUI_PAGE_WELCOME
Page custom ChooseComponents LeaveComponents
Page custom ChooseOptions LeaveOptions
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "The selected interfaces and shared engine are installed.$\r$\n$\r$\nFor a new web installation, open PBSGui - Configure Web from the Start menu to generate an access key, configure the listener and optional TLS, and start the web service.$\r$\n$\r$\nExisting jobs, credentials and encryption keys are preserved."
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  SetRegView 64
  SetShellVarContext all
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
  ${GetOptions} $Arguments "/COMPONENTS=" $Selection
  ${IfNot} ${Errors}
    StrCpy $Components $Selection
  ${EndIf}
  Call ValidateComponents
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

Function ChooseOptions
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
  ${NSD_CreateLabel} 0 98u 100% 36u "A new web installation applies its firewall choice after web configuration is completed. The port comes from that configuration."
  Pop $0
  nsDialogs::Show
FunctionEnd
Function LeaveOptions
  ${NSD_GetState} $PathCheckbox $AddPath
  ${NSD_GetState} $FirewallCheckbox $OpenFirewall
FunctionEnd

Function ValidateComponents
  ${If} $Components != "Desktop"
  ${AndIf} $Components != "Web"
  ${AndIf} $Components != "Cli"
  ${AndIf} $Components != "All"
    MessageBox MB_ICONSTOP "/COMPONENTS must be Desktop, Web, Cli or All." /SD IDOK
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
  !insertmacro MUI_HEADER_TEXT "Choose your interface" "The shared backup engine is installed with every choice."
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
  InitPluginsDir
  SetOutPath "$PLUGINSDIR\payload"
  File "/oname=pbsgui.exe" "{{main_binary_path}}"
  {{#each binaries}}
  File "/oname={{this}}" "{{no-escape @key}}"
  {{/each}}
  {{#each resources}}
  File "/oname={{this.[1]}}" "{{no-escape @key}}"
  {{/each}}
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
SectionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext all
FunctionEnd
Section Uninstall
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\Install-PBSGui.ps1" -Uninstall -InstallDirectory "$INSTDIR"'
  Pop $0
  ${If} $0 != 0
    SetErrorLevel 1
    Abort "Service removal failed. Files and configuration have been preserved."
  ${EndIf}
  Delete "$INSTDIR\pbsgui.exe"
  Delete "$INSTDIR\pbsgui-engine.exe"
  Delete "$INSTDIR\pbsgui-engine-x86_64-pc-windows-msvc.exe"
  Delete "$INSTDIR\pbsgui-web.exe"
  Delete "$INSTDIR\pbsgui-config.exe"
  Delete "$INSTDIR\pbsgui-cli.exe"
  Delete "$INSTDIR\Install-PBSGui.ps1"
  Delete "$INSTDIR\PBSGui.Installer.psm1"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\INSTALLATION.md"
  Delete "$INSTDIR\SECURITY-VALIDATION.md"
  Delete "$INSTDIR\SERVER-CORE.md"
  Delete "$INSTDIR\CLI.md"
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
