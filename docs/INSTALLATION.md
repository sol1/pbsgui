# Choose an interface during installation

The unified Windows graphical installer offers four choices:

| Choice | Installed applications |
| --- | --- |
| Original desktop | Original Tauri UI and shared backup engine |
| Web | Browser UI host, web configuration console and shared engine |
| CLI | Full interactive/scriptable terminal interface and shared engine |
| All three | Desktop, web, CLI and shared engine |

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

The graphical uninstaller removes the applications and their services, preserving
`%ProgramData%\pbsgui` and Windows-stored credentials/encryption keys. Keep an
independent copy of backup encryption keys before any system migration.
It also removes the PATH entry and firewall rule when this installer created
them, preserving pre-existing PATH entries and unrelated firewall rules.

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
