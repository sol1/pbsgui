# Requested release sequence

- Core 5: expedited SQL certificate preview/explicit acceptance and pinned trust;
  full-version installer filenames. Defer test/security/package gates at the
  operator's request, then run all deferred checks for the subsequent release.
- Core 6: guided PBS setup (host/auth, preview/accept certificate, datastore and
  optional namespace selection, automatic repository formatting with Advanced
  manual entry). Add configuration Show/Copy firewall command and automatic
  configuration failure fallback. Substitute the configured listener port in
  both positions in this exact template:

  ```powershell
  New-NetFirewallRule -DisplayName 'PBSGui web {ConfiguredPort}' -Direction Inbound -Protocol TCP -LocalPort {ConfiguredPort} -Action Allow
  ```

  Identify the target server and elevated PowerShell requirement. Run all
  deferred validation before publishing Core 6.
  Show the actual deployment build/version at pbsgui-config startup, in Show
  settings, and in the web Settings page, including the fork suffix and commit.
- Core 7: local user management, mandatory master-admin creation after initial
  access-key entry, required credentials for application access, and Admin,
  Config and Read-only role enforcement in the backend across web, desktop and
  CLI. Config may edit settings, connections and jobs. Admin additionally runs
  backups/restores and manages users. Read-only may only view data; no settings
  changes or starting operations. These role boundaries were explicitly selected.
  Config changes take effect on saved schedules without Admin approval; manual
  backup/restore actions remain Admin-only.

PBSGui remains independent of Common.UI and the operator's other applications.

## Core 9: minimum SQL backup credentials

Implement the full [Core 9 specification](plans/CORE9-MINIMUM-SQL-BACKUP-CREDENTIALS.md)
across web, CLI, desktop, engine, IPC/relay protocols, documentation and packages.
Use restricted selected-database backup credentials (default `pbsBackupUser`),
native backups to protected SQL-host staging, durable pending-upload recovery,
explicit provisioning preview/apply and separate temporary elevated restore
credentials. Preserve the engine's LocalSystem identity and existing data.
Release qualification requires a real restricted-login SQL/PBS backup/restore
test plus the specified failure, permission and compatibility scenarios.
This queued capability does not change the earlier release scope.
