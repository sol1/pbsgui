# Getting started

This guide applies to [{{branch}}]({{repo}}/tree/{{branch}}) in this fork.

## Choose a package

Open [Server Core workflow runs]({{repo}}/actions/workflows/headless.yml), choose
a successful run for `{{branch}}`, and download **pbsgui-server-core-windows-x64**.
The downloaded Actions artifact contains a versioned Windows ZIP and its `.sha256`
sidecar. Extract the Actions artifact first, then verify and extract the inner ZIP.
Do not use an upstream desktop installer when you want this fork's headless tools.

The package contains:

| File | Purpose |
| --- | --- |
| `pbsgui-engine.exe` | Backup engine, scheduler, SQL/VSS/PBS work and Windows service |
| `pbsgui-web.exe` | Authenticated HTTP/HTTPS UI host and its Windows service |
| `pbsgui-config.exe` | Console management of the web listener, TLS, access key and service |
| `pbsgui-cli.exe` | Full backup administration using menus or scripting commands |
| `Install-ServerCore.ps1` | Elevated installation and upgrades |
| `SERVER-CORE.md`, `CLI.md`, `LICENSE` | Offline setup/reference material and license |

Fork artifacts without configured signing credentials are unsigned. CI artifacts
are development builds rather than a published production release.

## Prerequisites

- Windows x64. The intended server targets include Windows Server 2019/2022/2025
  Core; qualify the actual server and its backup/restore environment before production.
- Administrator access to install services and run the local configuration/backup consoles.
- A PBS connection and API token with the required datastore/namespace rights.
  The current client targets PBS 4.2 or newer, as documented in the source project.
- For SQL backup, TCP/IP enabled and the engine's SQL identity granted the
  `sysadmin` access required by VDI. Integrated authentication uses the service
  account, normally `NT AUTHORITY\SYSTEM`.
- For remote browser access, a matching PEM certificate/private key, DNS and an
  administration-subnet firewall rule.

The packaged executables need no WebView2, IIS, Node.js, .NET application runtime
or separately installed Visual C++ Redistributable. PowerShell is used by the
installer; PowerShell 7+ is required by the operational test runner.

## Install the engine and web UI

From the extracted package, in an elevated PowerShell console:

```powershell
.\Install-ServerCore.ps1
```

The default directory is `C:\Program Files\PBSGui`. The installer registers and
starts `pbsgui-engine` and `pbsgui-web`. On first install, the web configuration
console opens. Record the generated administrator access key, configure HTTPS
and the listener as needed, then exit the console to finish installation.

The initial URL is `http://127.0.0.1:8079`, accessible on the server only. Server
Core users normally configure HTTPS for access from a workstation. Follow
[web configuration]({{wiki}}/Windows-Server-Core) for the exact listener, certificate,
session and firewall commands. The installer does not open firewall ports.

## Install only the engine and full CLI

```powershell
.\Install-ServerCore.ps1 -CliOnly
& 'C:\Program Files\PBSGui\pbsgui-cli.exe'
```

This installs the engine and complete terminal interface without configuring a
web service. For an existing installation with an active dependent web service,
use the full installer to upgrade both or stop the web service first. CLI-only
installation does not silently take over or stop an active web installation.

## Configure the first job

In an elevated terminal:

```powershell
cd 'C:\Program Files\PBSGui'
.\pbsgui-cli.exe status
.\pbsgui-cli.exe pbs add
.\pbsgui-cli.exe sql add      # optional, for SQL jobs
.\pbsgui-cli.exe jobs create
.\pbsgui-cli.exe jobs list
```

The forms guide you through connections, source paths/databases, the destination,
schedule, compression and encryption. You can also configure the same objects
from the browser. Paths refer to the backup server, not the workstation.

Run the new job and perform an actual restore into a new destination before
enabling a production schedule. See [backup/restore workflows]({{wiki}}/Backup-and-Restore)
and [operational testing]({{wiki}}/Operational-Testing).

## Upgrade and preserve data

Run the new full installer over the same installation directory outside active
backup/restore work. It stops and replaces the binaries, preserving
`%ProgramData%\pbsgui` and stored engine credentials. It refuses an unexpected
existing service binary location so an installation is not migrated silently.

Restarting just `pbsgui-web` does not stop the engine scheduler. Upgrading or
restarting the engine interrupts active work. Never clear an encryption key as
part of an upgrade: existing encrypted snapshots still need their original key.

## Build from source

On a Windows development machine with Rust/MSVC and C++ Build Tools:

```powershell
git clone --branch codex/development https://github.com/cormierconsulting/pbsgui.git
cd pbsgui
powershell -File scripts/build-server-core.ps1 -Version development
```

The ZIP and checksum are written under `dist`. For executable checks:

```powershell
pwsh -File scripts/Test-Operational.ps1 -Profile Offline
pwsh -File scripts/Test-Operational.ps1 -Profile Package -PackagePath .\dist\pbsgui-server-core-development-windows-x64.zip
```
