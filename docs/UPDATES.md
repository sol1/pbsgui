# Automatic application updates

Open **Settings > Application updates** as a PBSGui administrator. The engine
checks the published releases in `Cormier-Solutions-LLC/pbsgui`; it does not require
the desktop or web browser to stay open. Checks are enabled every six hours by
default. Automatic downloads and installation are off until you enable them.

Choose stable releases only or stable plus Cormier prereleases. The Core series
uses prereleases, so existing Core installations use the latter channel by
default. Releases are considered available only after their Windows ZIP and
checksum have both finished uploading. Older versions are never installed.

Automatic installation supports Windows x64 management installations with the
PBSGui engine service registered to the current installation directory. Isolated
foreground instances and Linux installations cannot automatically install a
Windows package. SQL-host agents are maintained separately.

## Download and install options

**Download updates automatically** stages a release in the engine's protected
configuration folder. SHA-256 must match the release checksum and GitHub's
asset digest when provided. GitHub downloads use normal HTTPS certificate
validation, independently of the optional SQL/PBS/Proxmox certificate override.

**Install updates automatically** additionally requires automatic checks and
downloads. Set the installation time in the server's local timezone and choose:

- Every day.
- Selected weekdays, including any combination from Monday through Sunday.
- A numbered day of the month, such as the 1st. A day beyond the month's end
  uses that month's last day.
- First, second, third, fourth or last occurrence of a weekday, such as first
  Monday or last Friday.

The installation window defaults to two hours. Updates retry while the engine is
busy, within that window; a missed window does not install later on an unselected
day. An overnight window may extend into the following day. The engine installs
at most once per scheduled window, including during a daylight-saving clock
repetition. Explicit **Install now** is independent of the automatic schedule.

The engine waits for active backups/restores and pending SQL uploads. Close the
desktop, CLI and configuration console before automatic installation. A manual
CLI install command can exit before the helper checks for open windows. Web
users can leave the browser open and reconnect after the services restart.

The updater retains the installed interface combination, application settings,
connections and credentials. It verifies the staged ZIP again, validates archive
paths, preserves the previous program files, then runs the package's installer
with `-Components Existing -NonInteractive`. If installation fails after services
stop, the helper attempts to restore those program files and restart services.
Update status, the helper log and any rollback directory remain under
`%ProgramData%\pbsgui\updates`. Program-file rollback does not replace a separate
application configuration backup.

## Manual controls and CLI

Settings provides **Check now**, **Download update** and **Install now (restart
services)**. The latest result and installation restrictions appear alongside
the installed and available versions.

```powershell
pbsgui-cli updates status
pbsgui-cli updates check
pbsgui-cli updates download
pbsgui-cli --yes updates install
pbsgui-cli updates configure --file C:\Protected\updates.json
```

Example: automatically install on the first Monday of each month at 03:00:

```json
{
  "enabled": true,
  "check_interval_minutes": 360,
  "include_prereleases": true,
  "auto_download": true,
  "auto_install": true,
  "schedule": {"type":"monthly_weekday","week":1,"weekday":1,"hour":3,"minute":0},
  "install_window_minutes": 120
}
```

Weekday numbers use Sunday=0, Monday=1 through Saturday=6. A weekly schedule uses
`{"type":"weekly","days":[1,2,3,4,5],"hour":3,"minute":0}`; a monthly day uses
`{"type":"monthly","day":1,"hour":3,"minute":0}`. Use `week: -1` for the last
weekday of a month. Update settings are included in configuration backups;
downloaded packages, logs and transient update state are excluded.
Normal configuration restoration disables automatic installation unless original
schedules are explicitly resumed.
