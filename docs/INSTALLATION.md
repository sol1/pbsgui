# Choose an interface during installation

The unified Windows graphical installer offers these choices:

| Choice | Installed applications |
| --- | --- |
| Original desktop | Original Tauri UI and shared backup engine |
| Web | Browser UI host, web configuration console and shared engine |
| CLI | Full interactive/scriptable terminal interface and shared engine |
| All three | Desktop, web, CLI and shared engine |
| Backup service only | SQL-host engine service and maintenance scripts; managed from PBSGui elsewhere |

The independently downloadable `pbsgui-service_VERSION_x64-setup.exe` and service
ZIP contain no UI or WebView2 payload. See [SERVICE.md](SERVICE.md) for enrollment,
approved staging roots, role permissions and the network connections required.

Desktop needs Windows Desktop Experience and Microsoft Edge WebView2. It is
unavailable on Windows Server Core. Web and CLI need neither WebView2 nor IIS.
WebView2 is installed only for Desktop/All selections; the offline installer
includes its runtime, while the online installer downloads it when needed.
Both verify the runtime installer's trusted Microsoft Authenticode signature
before running it. See [SECURITY-VALIDATION.md](SECURITY-VALIDATION.md) for scan
results, resolved advisory warnings and SQL certificate requirements.

Run the installer elevated, select an interface, then choose the installation
folder. Close the desktop application including its tray icon before upgrading,
and install outside active backup/restore work. Every choice installs the engine
as a LocalSystem automatic-start service. Web has a separate dependent service.

Both installers also ask whether to **add PBSGui to the system PATH** and, for
Web/All, **allow incoming web access through Windows Firewall**. Both are opt-in.
PATH takes effect in new terminals. The firewall rule uses the configured TCP
port, the web executable, Domain/Private profiles and `LocalSubnet` remote scope.
For a new web installation, the choice is saved and applied after configuration;
no unconfigured port is opened. It does not change the listener binding or TLS.

## Console and unattended installation

The ZIP's console installer presents the same choices:

```powershell
.\Install-PBSGui.ps1
.\Install-PBSGui.ps1 -Components Web
.\Install-PBSGui.ps1 -Components Cli -NonInteractive
.\Install-PBSGui.ps1 -Components Desktop
.\Install-PBSGui.ps1 -Components All
.\Install-PBSGui.ps1 -Components Web -NonInteractive -AddToPath -OpenFirewall
```

The smaller Server Core ZIP contains Web and CLI payloads. Desktop/All require
the unified installer or unified `pbsgui-windows-*-windows-x64.zip`, which includes
`pbsgui.exe`. `Install-ServerCore.ps1` forwards to the same installer; its existing
`-CliOnly` option remains an alias for `-Components Cli`.

For the graphical executable, unattended component selection is:

```powershell
.\pbsgui_VERSION_x64-setup.exe /S /COMPONENTS=Cli
.\pbsgui_VERSION_x64-setup.exe /S /COMPONENTS=Web
.\pbsgui_VERSION_x64-setup.exe /S /COMPONENTS=All
.\pbsgui_VERSION_x64-setup.exe /S /COMPONENTS=Web /ADDTOPATH /OPENFIREWALL
```

Future release installers include the full tag version (without its leading `v`),
including the fork subversion. For example, Core 5 will use
`pbsgui_0.4.0-cormier-core.5_x64-setup.exe` and
`pbsgui_0.4.0-cormier-core.5_x64-setup-online.exe`. In the commands above,
replace `VERSION` with that full version. Existing Core 4 and older published
assets retain their original filenames. CI downloads include a commit and
workflow run/attempt identifier; local batch builds include a commit and timestamp.

`/D=C:\Program Files\PBSGui` can select a directory and must be the last NSIS
argument. Unattended console installation requires an explicit component choice.
Omitting the PATH/firewall flags leaves them unchanged. Console installations can
set `-FirewallRemoteAddress '10.20.30.0/24'` to restrict access to an administration
subnet instead of the default local subnet.
`-PlanOnly -Components All` validates the package and shows the selected files
without changing services or requiring elevation. The ZIP does not install
WebView2 itself; Desktop/All require an existing runtime or the graphical installer.

## First web configuration

For a new interactive console installation, the web configuration wizard opens.
Record the one-time access key, configure the listener/optional TLS and exit to start
the web service. The graphical installer and `-NonInteractive` deliberately leave
new web installations pending configuration; they do not put an access key in
installation logs or start an unconfigured listener.

Open **PBSGui - Configure Web** from the Start menu, or run elevated:

```powershell
& 'C:\Program Files\PBSGui\Install-PBSGui.ps1' -ConfigureWebOnly
```

This opens the configuration console, registers the web service and starts it if
the listener is enabled. An existing valid web configuration is preserved and
its service is restarted by a Web/All upgrade. See [SERVER-CORE.md](SERVER-CORE.md)
for HTTPS, access keys and listener settings, and [CLI.md](CLI.md) for terminal use.

## Existing installations

Selection installs or upgrades the requested interfaces. Existing unselected
interfaces, jobs, schedules, connections, credentials and encryption keys are
preserved. It does not remove an interface just because another was selected.
An active web service must be upgraded with Web/All, or explicitly stopped before
a Desktop/CLI install, because it depends on the shared engine. Services already
registered in another directory cause a preflight failure before any are stopped.
The old engine sidecar filename in the selected directory is migrated automatically.

## Local maintenance and full wipe

Setup offers Install/upgrade or Uninstall. Setup and the installed uninstaller
offer a **permanently wipe configuration, credentials and encryption keys**
checkbox. Console setup offers install, inventory, uninstall, full wipe and
WinRM check/setup. Uninstall without wipe retains settings and credentials.

Run locally on the server from an extracted new package or the new installation,
in elevated **Windows PowerShell 5.1**. No WinRM session is required:

```powershell
.\Manage-PBSGui.ps1 -Operation Inventory
.\Manage-PBSGui.ps1 -Operation Uninstall -ExpectedComputerName ausdbprod01
# Destructive: delete local PBSGui configuration, certificates and keys too.
.\Manage-PBSGui.ps1 -Operation Uninstall -Wipe -ExpectedComputerName ausdbprod01
.\Install-PBSGui.ps1 -Uninstall -Wipe
# New graphical setup / installed uninstaller, unattended:
.\pbsgui_VERSION_x64-setup.exe /S /UNINSTALL /WIPE
& 'C:\Program Files\PBSGui\uninstall.exe' /S /WIPE
```

Inventory finds standard directories, registered custom directories and service
executable directories, including the original engine sidecar. Removal stops
web before engine, removes application files, registrations, shortcuts and exact
machine/current-user PATH entries. Firewall removal is limited to the local
PersistentStore and rules with exact PBSGui names and owner groups:
`PBSGui-Web` / `PBSGui Installer Web Access`, numeric `PBSGui-Web-Port-PORT` /
`PBSGui Engine Port Access`, and `PBSGui-WinRM` / `PBSGui Remote Management`.
Older unmarked installer rules also require `firewall_created: true` in that
installation's `install-options.json` and an application filter pointing to its
exact `pbsgui-web.exe`. Upgrades update verified installer rules in place and
refuse conflicting ownership. Missing or uncertain ownership is preserved for
manual review, including manually copied `PBSGui web PORT` commands. Display
names or matching ports alone never establish ownership. Windows/domain rules
and unrelated rules/files in custom directories stay. Broad
paths and reparse points are rejected before removal.

Full wipe also removes `%ProgramData%\pbsgui` (including generated TLS files) and
app-specific `au.com.sol1.pbsgui` WebView storage in Windows profiles. It deletes
generic Credential Manager targets ending in `.pbsgui`, for the invoking account
and LocalSystem. The SYSTEM helper uses a temporary admin/SYSTEM-only scheduled
task with timeout and cleanup. Secret blobs are never read/logged. Errors report
incomplete removal; completed steps are not rolled back. Shared WinRM/WebView2,
external certificate files, SQL databases and remote PBS repositories stay.

Windows vaults belong to individual accounts. Historical credentials under other
users cannot be verified from this account. Sign in as each such user and run
`Manage-PBSGui.ps1 -Operation PurgeCurrentUserCredentials`. A currently configured
custom service account blocks full wipe before services stop; clear credentials
as that identity, then remove/reconfigure that service before retrying. A verified
all-account wipe requires completing these account-specific steps.

## Optional WinRM setup and diagnostics

Both installers offer **Enable Windows PowerShell remoting (WinRM)**, off by
default. Console unattended setup uses `-EnableWinRM`; graphical setup uses
`/ENABLEWINRM`. This runs Windows `Enable-PSRemoting -Force` and an authenticated
local check using Windows authentication defaults. It restores built-in WinRM
firewall enablement to its previous state and creates `PBSGui-WinRM`: inbound TCP
5985, WinRM service only, Domain/Private, LocalSubnet. Uninstall removes that rule;
the shared Windows service/listeners remain configured. It does not change
TrustedHosts, enable Basic/unencrypted authentication or bypass certificates.
Windows remoting is shared with other software and is retained on uninstall.

```powershell
.\Install-PBSGui.ps1 -Components Web -NonInteractive -EnableWinRM
.\Manage-PBSGui.ps1 -Operation CheckWinRM
.\Manage-PBSGui.ps1 -Operation EnableWinRM
# Allow a specific VPN administrator instead of the local subnet:
.\Manage-PBSGui.ps1 -Operation EnableWinRM -WinRMRemoteAddress 10.10.200.105
# From the workstation; password is prompted, never stored by PBSGui:
.\Manage-PBSGui.ps1 -Operation CheckWinRM -ComputerName ausdbprod01 -Credential (Get-Credential)
# Append -UseSSL for a separately configured, trusted HTTPS WinRM listener.
```

A Negotiate failure such as `0x80090350` preserves the original error, recommends
checking credentials/domain trust/SPN/listener/firewall, and states that **no
install/uninstall was attempted**. A listener alone does not fix authentication.
The diagnostic only checks WinRM; it never performs a remote installation or
opens PBSGui's web port. Use local maintenance while authentication is blocked.

## Build

```powershell
scripts\build-windows-installer.bat
# Or, with all five executables already built:
powershell -File scripts/build-server-core.ps1 -SkipBuild -IncludeDesktop
```

The release workflow builds both offline/online selectable graphical installers,
the headless ZIP and unified ZIP. Development workflow artifacts also include
selectable installers and both ZIP variants. Unsigned fork artifacts remain
unsigned; component selection does not change signing requirements.
