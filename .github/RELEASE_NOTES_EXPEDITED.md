# PBSGui Cormier Core 0.4.0-cormier-core.9 — expedited test release

This cumulative release includes Core 6 guided PBS setup/firewall/version features,
Core 7 local accounts and roles, Core 9 restricted SQL backup credentials, and
agent-free Always On routing through one logical saved connection.

- Mandatory username/password access across web, desktop and CLI. Initial access
  key entry is followed by master-administrator creation. Admin, Config and
  Read-only roles are enforced by the engine. Config schedule edits run automatically.
- SQL credential wizard defaults to `pbsBackupUser`, previews effective permissions
  and database grants, reviews replica certificates, and saves only the generated
  runtime secret in the engine vault. Temporary provisioning credentials are not saved.
- Native SQL disk staging replaces routine VDI backup. Durable operation journals,
  exact SQL history correlation and hash-checked file/relay transfer retain completed
  backups until PBS commits. Pending work is retried before further database backups.
- One DB01 connection can include reviewed DB02 endpoints without a separate saved
  connection or DB02 PBSGui installation. Remote SQL writes to a protected DB01 UNC
  share. Configure SQL service identities, TDS/SMB access and staging before testing.
- Restores require separate temporary elevated SQL credentials. Browser SQL
  provisioning/restore credentials require HTTPS. Existing snapshots remain usable.
- IPC is v12; relay protocol is 2. Update proxy/agents together. Existing SQL jobs
  need staging configuration; they never silently fall back to privileged VDI backup.
- ZIPs include account/SQL instructions and an offline SQL credential-script generator.

**Validation is deliberately deferred to Core 10 at the operator's request.**
Compilation is required for packaging; this publication does not mean tests, lint,
security/vulnerability scans or native package checks passed. Live restricted-login
SQL/PBS backup/restore and failover qualification has not been performed.
This fork's artifacts are unsigned.

Installers have unique full-version names:
`pbsgui_0.4.0-cormier-core.9_x64-setup.exe` and
`pbsgui_0.4.0-cormier-core.9_x64-setup-online.exe`.
Numeric Windows product metadata remains 0.4.0; deployment build identifies Core 9.
