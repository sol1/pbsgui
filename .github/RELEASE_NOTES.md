# PBSGui Cormier Core 0.4.0-cormier-core.6

This fork prerelease adds guided PBS server setup, configured-port firewall commands and deployment version visibility. It includes Core 5's SQL certificate trust option and restores normal validation gates after that expedited release.

## Guided PBS setup

1. Open **PBS servers** and enter a name, hostname/IP and port (default 8007).
2. Enter the PBS user, realm and API token name separately.
3. **Preview certificate**, review its identity, validity dates and SHA-256 fingerprint, then explicitly accept it. Preview sends no API credentials. Verify the fingerprint through a trusted channel.
4. Enter the API token secret and **Load destinations**. Choose an accessible datastore and optional namespace. Manual entry is available if namespace discovery is unavailable.
5. **Test and save** checks the token's backup permissions before saving. PBSGui constructs the repository string for you.

**Advanced manual entry** preserves the existing repository/fingerprint workflow. Editing an existing token connection loads its separate fields. Changing the server or token identity requires the token secret again. Connections require the accepted fingerprint, including for self-signed or expired certificates; changed certificates require a new preview and acceptance.

## Firewall and deployment identity

`pbsgui-config` shows the full deployment version and commit at startup and in **Show settings**. Web **Settings** shows the same identity.

The console and web Settings offer **Show/Copy command** and an explicit **Try to enable** action for the saved listener port. For port 8585 the manual command is:

```powershell
New-NetFirewallRule -DisplayName 'PBSGui web 8585' -Direction Inbound -Protocol TCP -LocalPort 8585 -Action Allow
```

Run it in elevated PowerShell on the indicated PBSGui server. Automatic setup uses the existing owned Domain/Private rule; the exact manual command above uses Windows' default profiles. Failure leaves the command available to copy. Opening a rule does not start/restart the listener; test inbound reachability from another computer.

```powershell
pbsgui-config show
pbsgui-config firewall --show-command
pbsgui-config firewall --try-enable
```

## SQL certificate trust carried forward from Core 5

SQL connections include **Trust server certificate**. Selecting it requires preview and explicit acceptance, but does not require valid dates, a trusted issuer or a matching hostname. The accepted SHA-256 pin is checked before SQL login; certificate changes block authentication. Leave it unchecked for normal CA/hostname validation. CLI SQL connection forms support the same flow; `pbsgui-cli sql certificate HOST --port 1433` previews without logging in.

## Installation and validation

Installer filenames include the complete release version, including the fork suffix, for both offline and online variants. Windows numeric product metadata remains 0.4.0. Desktop, Web, CLI and All selections remain available; WebView2 is only installed for Desktop/All. Existing connections, schedules and listener settings are retained on upgrade.

Normal Rust, frontend, security, Windows packaging and native package checks are required for this release. Added isolated TLS fixtures exercise accepted/rejected SQL pins before credentials, PBS preview without credentials, pinned destination discovery, secret redaction and IPv6 repository handling. Package checks compare browser/console deployment identity and the configured-port firewall command. See workflow results for the exact commit and reports.

This is an unsigned prerelease. No live server deployment, SQL/PBS change or wipe occurs when publishing it. Automated fixtures do not qualify real Server Core installation, VSS, SQL/PBS recovery, reboot behavior or Always On failover. Local user accounts and roles are scheduled for Core 7; Core 6 keeps access-key web sign-in and protected local OS access.

[Setup](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.6/docs/SERVER-CORE.md) | [CLI](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.6/docs/CLI.md) | [Testing](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.6/docs/OPERATIONAL-TESTS.md) | [Wiki](https://github.com/cormierconsulting/pbsgui/wiki)
