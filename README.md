# pbsgui

The Windows installer now offers **Original Desktop, Web, CLI or All three**.
Every choice includes the shared backup engine. The ZIP console installer offers
the same selection with `Install-PBSGui.ps1 -Components Web` (or `Desktop`, `Cli`,
`All`). Desktop requires Desktop Experience; choose Web or CLI on Server Core.
See [installation choices and unattended setup](docs/INSTALLATION.md).

This fork provides a **web interface and console configuration application for
Windows Server Core**. Build or download the headless Server Core ZIP, run
`Install-ServerCore.ps1` from an elevated console, and launch `pbsgui-config.exe`
to manage the listener, HTTPS, administrator access key and web service. See
[Server Core installation and configuration](docs/SERVER-CORE.md). The existing
desktop client remains optional; headless builds do not require WebView2.

For a complete terminal interface, launch **`pbsgui-cli.exe`** for guided menus,
or use its `jobs`, `pbs`, `sql`, `snapshots`, `restore`, `keys`, `notifications`
and `metrics` commands for scripts. It connects directly to the engine even when
the web interface is stopped. See the [CLI guide](docs/CLI.md).

**Back up Windows and Microsoft SQL Server to a
[Proxmox Backup Server](https://www.proxmox.com/en/products/proxmox-backup-server)
through a browser or the optional Windows desktop client, and restore to any point in time.**

pbsgui talks to PBS through a clean-room reimplementation of the PBS backup
protocol, so it runs natively on Windows without the Linux-only official client.
It is built for SQL Server: standalone instances, Failover Cluster Instances, and
Always On Availability Groups, with full and transaction-log chains and restore to
a moment in time.

![Jobs dashboard](docs/screenshots/pbsgui-joblist.png)

> Early release. Test against non-production data first, and please report issues.

## Features

- **SQL Server backup, done right.** Stream backups straight to PBS over the
  Virtual Device Interface, with no on-disk staging. Pick what you want to be able
  to restore, not a raw backup type: **point-in-time recovery** (scheduled fulls
  plus frequent log backups that also truncate the log), **daily restore points**,
  or a **secondary copy** (copy-only fulls that coexist with another backup tool).
- **Restore to the second.** Recover a database to any moment in the retained
  window (the covering full plus its log chain, replayed with `STOPAT`), or to a
  chosen full, over the original name or a new one.
- **Always On and Failover Cluster aware.** Install on every node; it coordinates
  through SQL Server with no link between the pbsgui instances. Exactly one node
  backs up at a time and it follows failover automatically.
- **Relay mode for fleets.** Run a thin agent on the SQL Server host and move the
  backup CPU (chunking, compression, encryption, upload) to a separate proxy
  machine, so the database server keeps its cores. See
  [docs/RELAY.md](docs/RELAY.md).
- **File and folder backup** with content-defined chunking and incremental
  deduplication, so repeat backups are fast and small. Files are read from a VSS
  snapshot, so open and locked files (such as user profiles) are backed up, and
  anything that still cannot be read is skipped and reported, not fatal. Browse
  snapshots and restore in full or by selected files.
- **Compression and encryption.** zstd compression before upload (on by default,
  never inflates incompressible data) and optional client-side AES-256-GCM, byte
  compatible with the PBS scheme; keys live in the Windows Credential Manager and
  never reach the server.
- **Runs unattended as a Windows service.** Scheduled jobs run with the GUI closed
  and across logoff and reboot. A tray icon and a jobs dashboard show status and
  size-over-time, and live progress lets you see, and stop, a backup that is still
  running, including one the scheduler started in the background.
- **Notifications** on success, failure, and a stalled point-in-time chain, via
  email (SMTP) and a Slack-compatible webhook.
- **Optional Prometheus metrics** (an HTTP `/metrics` endpoint or a textfile), off
  by default and secret-free.

See [docs/STATUS.md](docs/STATUS.md) for the full list of what works, what is in
progress, and the roadmap.

## Requirements

- Building from source requires **Rust 1.92 or newer** and the committed lockfile.
- **Proxmox Backup Server 4.2 or newer** (older 3.x servers reject the backup at
  the protocol upgrade and are not supported).
- **Windows x64**, including Windows Server Core, for the headless package. Use a
  browser on a workstation to manage the server. WebView2 is required only for the
  optional desktop client.
- For SQL Server: **TCP/IP enabled** on the instance, and the engine's service
  identity (`NT AUTHORITY\SYSTEM`) in the **`sysadmin`** server role. pbsgui detects
  and flags a disabled TCP/IP during discovery and tells you the fix.

## Install

For this fork's web interface, download the **pbsgui-server-core-windows-x64**
artifact from [Server Core workflow runs](https://github.com/Cormier-Solutions-LLC/pbsgui/actions/workflows/headless.yml),
or build it with `scripts/build-server-core.ps1`. Extract the ZIP and run
`Install-ServerCore.ps1` in an elevated PowerShell console. Launch
`pbsgui-config.exe` to configure HTTPS, the listener and administrator access key.
See [SERVER-CORE.md](docs/SERVER-CORE.md) for complete instructions. Fork builds
without signing credentials are unsigned.

### Optional upstream desktop client

For the original desktop client, download an installer from the
[latest release](https://github.com/sol1/pbsgui/releases/latest). Two are attached;
pick one:

- **`pbsgui_<ver>_x64-setup.exe`** (full, ~200 MB) bundles the WebView2 runtime and
  installs with no internet access. Use this for air-gapped servers.
- **`pbsgui_<ver>_x64-setup-online.exe`** (small) downloads the WebView2 runtime at
  install time if it is missing. Use this when the machine has internet.

1. Download and run one of the installers.
2. The installer and binaries are code-signed by Sol1 Pty Ltd (from v0.3.0-rc.5).
   Older releases are unsigned, so SmartScreen may warn on those: choose
   **More info -> Run anyway**.
3. The installer registers and starts the `pbsgui-engine` background service and
   opens the app. Add a PBS server and (optionally) a SQL Server connection, then
   create a job.

To upgrade, run the new installer over the old one: it restarts the service for you
and keeps your jobs, connections, servers, settings, and secrets.

## How it works

The **engine** does the privileged backup work (PBS protocol, scheduler, SQL Server,
secret storage) as a LocalSystem Windows service. The **web host** runs as a separate
service, authenticates browser sessions, serves the embedded UI, and bridges requests
and streamed progress to the engine's administrator-only named pipe. Closing the
browser or restarting the web host does not stop scheduled backups.
**pbsgui-config.exe** manages web settings and the web service from a console.
The optional desktop client connects directly to the same engine, with elevation.
See [SERVER-CORE.md](docs/SERVER-CORE.md) and [ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Good to know

- **Run the configuration console elevated.** Remote browser access requires
  the generated administrator access key. The default listener is HTTP on all
  IPv4 interfaces at port 8079. TLS enforcement is optional, defaults off and uses
  an automatic machine certificate until a replacement is installed. The engine schedules jobs
  whether or not a browser is open.
- **Encryption keys cannot be recovered.** If you lose a key, backups made with it
  cannot be restored, by anyone. The key is shown only once, when you create or
  import it, so copy it into a password manager then.
- **Always On:** give each replica's job the same backup id (it defaults to the
  Availability Group name) so they share one continuous chain.

## Documentation

- [docs/](docs/README.md) - index, overview, why pbsgui exists, and the guides below.
- [SERVER-CORE.md](docs/SERVER-CORE.md) - web interface, console configuration and headless package.
- [CLI.md](docs/CLI.md) - complete terminal menus, scripting commands and secret handling.
- [DEPLOYMENT.md](docs/DEPLOYMENT.md) - install and run in production.
- [ALWAYS-ON.md](docs/ALWAYS-ON.md) - back up an Always On availability group.
- [RELAY.md](docs/RELAY.md) - deploy relay mode (thin agent plus proxy).
- [STATUS.md](docs/STATUS.md) - what works, what is in progress, and planned.
- [ARCHITECTURE.md](docs/ARCHITECTURE.md) - components, the SQL backup strategy, and the relay.
- [DEVELOPERS.md](docs/DEVELOPERS.md) - build from source, run, and test.
- [TESTING.md](docs/TESTING.md) - the test tiers and the manual integration pass.
- [OPERATIONAL-TESTS.md](docs/OPERATIONAL-TESTS.md) - executable operational scenarios and reports.

## Building from source

pbsgui is a Cargo workspace with a static front end. See
[docs/DEVELOPERS.md](docs/DEVELOPERS.md) for prerequisites, building the app and
installer, and the development loop.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

## Automatic updates

Settings > Application updates checks the GitHub releases in
[Cormier-Solutions-LLC/pbsgui](https://github.com/Cormier-Solutions-LLC/pbsgui).
Configure automatic downloads and an installation window for selected weekdays,
a day of the month, or patterns such as first Monday. The Windows updater retains
the installed interfaces and waits for active backup/restore work. See
[automatic update settings and CLI commands](docs/UPDATES.md).