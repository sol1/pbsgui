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

## Expedited cumulative Core 9 and verified Core 10

The operator requested Core 6-9 and the additional agent-free Always On changes
as one expedited build. Core 6 is already published. Core 9 includes Core 7 and
Core 9 features cumulatively; no separate Core 8 feature scope was assigned.
Standard tests, lint, scans and package validation are deferred for this exact
Core 9 test tag. Core 10 restores all normal verification and fixes findings.
Live SQL/PBS qualification requires explicitly designated disposable targets;
publication of the expedited build is not a claim that qualification passed.

For agent-free SQL Server 2019 deployments, allow one DB01 logical connection
with reviewed replica endpoints and SQL-visible restricted UNC staging on DB01.
DB02 requires no separate saved connection and no PBSGui/relay installation in
this mode. Existing relay deployments gain locally confined native file transfer.
See [SQL credentials](SQL-CREDENTIALS.md) and [accounts](LOCAL-ACCOUNTS.md).

Core 9 was published as v0.4.0-cormier-core.9 from merge 7d4d01a.
Core 10 removes the exact-tag validation bypass, adds account/native staging
regressions, fixes verification findings, and requires the normal CI/release gates.

## Core 11 and Core 12

Core 11 restricts firewall cleanup to exact app-owned local rules, preserving
manual labels, unrelated ports/rules and built-in Windows rules. It is published
as v0.4.0-cormier-core.11 from merge 70d94c5 with normal CI/package/security gates.

Core 12 separates SQL-host service installation from management. Provide a small
service-only installer/ZIP and a Service selection in the combined installer.
Manage enrollment, approved staging configuration, status and backup jobs from
PBSGui. Remote restart, upgrade and uninstall are explicitly outside this scope.
Agent-free Always On remains available. TLS-enabled web listeners redirect plain
HTTP to HTTPS on the same configured port, without adding another firewall rule.

## Core 13

Authenticate application users through Proxmox VE realms after a root@pam setup
step. Create PBS-SQL-Backup (description: PBS SQL Backup) as the application access
group; members default to Read-only, with explicit Config/Admin mappings. Preserve
MFA and require HTTPS for web credential entry. Keep root passwords out of saved
configuration and provision only a scoped read-only group-reader credential.
Local admin uses a CLI-generated, ten-minute, single-use recovery token. Joining
disables permanent local passwords and existing local password sessions. Web
OpenID redirects use bound state; desktop/CLI OpenID and browser-bound security
keys can use fully authenticated Proxmox tickets. Run normal verification gates.

## Core 14

Correct server-level permission checks so capable temporary administrators can
provision restricted SQL credentials. Prompt to add discovered Always On replicas
and trust their displayed certificates, then rerun preview automatically. Explain
creation blockers beside the button and retain explicit final review. Publish
the normal installer and ZIP variants with all CI and release package gates.

## Core 15

Repair nested installer resource extraction. Preserve permanent local Admin
access independently of Proxmox trust/availability and repair console input modes.
Provide explicit persisted Proxmox certificate rotation without rejoining. Add
password-encrypted application configuration download, scheduled PBS jobs and
portable staged recovery of settings, credentials and backup encryption keys.

## Core 19 — Automatic application updates

Adds GitHub release checks, configurable download/install policy, local-time
weekday/monthly/ordinal-weekday installation windows and manual controls. Uses
the canonical Cormier-Solutions-LLC/pbsgui repository. Windows upgrades verify
checksums, preserve installed components, defer active work and use a separate
helper with program-file rollback. See [UPDATES.md](UPDATES.md).