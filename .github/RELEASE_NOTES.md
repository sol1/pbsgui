# PBSGui Cormier Core 0.4.0-cormier-core.3

This fork prerelease includes merged PRs [#4](https://github.com/cormierconsulting/pbsgui/pull/4) and [#5](https://github.com/cormierconsulting/pbsgui/pull/5).

## Changes in cormier-core.3

- `pbsgui-engine port-access` offers **Try to enable**, **Show command** and Cancel, with `--try-enable` and `--show-command` flags. Redirected input safely defaults to printing the command. The owned inbound TCP rule covers Domain/Private networks, allows any remote address and refuses foreign ownership. It does not change the listener or Public profiles.
- Graphical/console setup offers local uninstall and explicit **full wipe**. Removal discovers standard, registered and service install directories; removes application files/services, PATH entries, registrations/shortcuts and documented installer/helper/manual firewall rules.
- Full wipe additionally removes local settings, generated TLS files, app-specific WebView storage and PBSGui credentials under SYSTEM and the invoking account. Other accounts require their own credential cleanup; custom service accounts block wipe before service removal. Errors report incomplete removal.
- WinRM setup is optional and off by default. It preserves Windows authentication defaults, restores prior built-in firewall enablement and creates an owned TCP 5985 rule (WinRM service, Domain/Private, LocalSubnet). Uninstall removes that rule; shared Windows service/listeners remain configured.
- Local install/uninstall works without WinRM. Remote diagnostics retain authentication errors such as `0x80090350`, support explicitly prompted credentials and state that no remote install/uninstall occurred. TrustedHosts, Basic/unencrypted authentication and certificate verification are not weakened.
- New tests cover firewall ownership/lifecycle, uninstall versus wipe, wrong-host/reparse/broad-path rejection, WinRM failure/restoration and protected SYSTEM helper transport using a harmless fixture. Both release ZIPs undergo native lifecycle/HTTPS checks before publication.

## Engine firewall helper

Run locally; applying the rule requires an elevated administrator console:

```powershell
.\pbsgui-engine.exe port-access --port 8097
.\pbsgui-engine.exe port-access --port 8097 --show-command
.\pbsgui-engine.exe port-access --port 8097 --try-enable
```

Opening 8097 does not move an existing 8079 listener. To change it too:

```powershell
.\pbsgui-config.exe set --listen 0.0.0.0:8097 --enforce-tls false --restrict-public-url false
.\pbsgui-config.exe service restart
.\pbsgui-config.exe test --json
```

From another computer run `Test-NetConnection SERVER -Port 8097`. Local checks and saved allow rules do not prove inbound firewall/routing access.

## Local maintenance

Run from the extracted Core 3 package or installation, locally on the target in elevated Windows PowerShell 5.1:

```powershell
.\Manage-PBSGui.ps1 -Operation Inventory
.\Manage-PBSGui.ps1 -Operation Uninstall -ExpectedComputerName SERVER
# Destructive: also remove local settings, certificates and encryption keys.
.\Manage-PBSGui.ps1 -Operation Uninstall -Wipe -ExpectedComputerName SERVER
# Optional Windows remoting setup:
.\Manage-PBSGui.ps1 -Operation EnableWinRM
# Or restrict WinRM to a specific administrator/VPN address:
.\Manage-PBSGui.ps1 -Operation EnableWinRM -WinRMRemoteAddress 10.10.200.105
```

Unattended setup supports `/S /UNINSTALL /WIPE`; the installed uninstaller supports `/S /WIPE`. Console setup supports `-EnableWinRM`; graphical setup supports `/ENABLEWINRM`. Historical credentials under other Windows accounts must be cleared while signed in as each account, with `Manage-PBSGui.ps1 -Operation PurgeCurrentUserCredentials`.

## Installation, upgrades and boundaries

Desktop, Web, CLI and All selections remain available. WebView2 is installed only for Desktop/All. PATH, web firewall and WinRM setup are opt-in. Core 2 transport defaults remain: new web configurations listen on `0.0.0.0:8079`, TLS enforcement and URL restrictions default off, and existing explicit settings survive upgrades. Browser authentication is required. Enabling TLS uses an automatic machine certificate until a replacement is installed separately.

Windows numeric product/file metadata remains **0.4.0**. Use `pbsgui-engine.exe version` to identify **0.4.0-cormier-core.3**. Previous releases may reject fields saved by Core 2/3; downgrade is not an automatic reverse configuration migration.

This is an unsigned fork prerelease. Wipe destroys local encryption keys, while remote PBS backups, SQL databases, external certificate files and shared Windows components remain. Other-user vault cleanup must be verified separately. HTTP is unencrypted unless TLS is enabled. Automated scans/tests do not replace live Server Core, PBS/SQL/VSS recovery or reboot qualification. No server deployment or wipe is performed by publishing this release.

[Installation and maintenance](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.3/docs/INSTALLATION.md) | [Server Core](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.3/docs/SERVER-CORE.md) | [CLI/firewall helper](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.3/docs/CLI.md) | [Security](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.3/docs/SECURITY-VALIDATION.md) | [Wiki](https://github.com/cormierconsulting/pbsgui/wiki)
