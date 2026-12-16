# PBSGui Cormier Core 0.4.0-cormier-core.10

Core 10 verifies and fixes the cumulative Core 9 changes: guided PBS setup, local
accounts/roles, restricted native SQL backup credentials, durable staging and
single-connection agent-free Always On.

- Restore normal release/package gates. Run workspace lint/tests, browser and real
  engine/web/CLI interoperability, Windows operational/package checks, security and
  dependency-vulnerability scans before publication.
- Add master-bootstrap race, key-only denial, raw IPC role, session revocation,
  staged-file integrity/path and primary-routing regressions.
- Fix Windows debug CLI stack exhaustion and validate saved service configuration
  before installer interruption without prompting in an installer child process.
- Reject known missing transaction-log ranges and recovery-fork/family mismatches
  before starting a point-in-time restore.
- Test packaged username/password setup against an isolated real engine, including
  HTTP/HTTPS, negotiated HTTP/2, port diagnostics, session logout and host restart.
- Permit reviewed SQL certificate/password recovery updates while pending, keeping
  connection identity and staging fixed. Check relay-to-SQL host mapping before backup.
- Include offline SQL script-generation checks and preserve unique full-version
  installer names for both offline and online variants.

Initial access-key entry must be followed by master-administrator creation. All
three interfaces require username/password. Config users may save schedules that
run automatically; Admin is required for manual backups/restores/user management.
Existing SQL jobs need restricted staging configured before the next backup.
Agent-free remote SQL uses a protected UNC share on the engine host; no separate
DB02 saved connection or PBSGui installation is required for this mode.

Standard automated verification is separate from live SQL/PBS qualification.
Live SQL Server 2019 restricted-login backup/restore, failover and outage tests
require explicitly designated disposable targets and are not claimed here.
This fork's artifacts are unsigned.

Installers: `pbsgui_0.4.0-cormier-core.10_x64-setup.exe` and
`pbsgui_0.4.0-cormier-core.10_x64-setup-online.exe`.
