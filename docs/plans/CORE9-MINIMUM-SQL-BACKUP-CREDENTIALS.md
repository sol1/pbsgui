# Core 9: Minimum SQL Backup Credentials

## Summary

Include this capability in the Core 9 build, covering the web interface, CLI, desktop interface, engine, documentation, and packages.

Routine SQL backups will work without `sysadmin`. Add **Create required credentials**, defaulting to `pbsBackupUser`, with access limited to selected databases. Use separate elevated credentials for restores and administration.

## Backup implementation

- Replace VDI for backup operations with native `BACKUP DATABASE` and `BACKUP LOG` to restricted staging files, then upload those files to PBS. Preserve existing protection plans, scheduling, encryption, compression, and snapshot formats.
- Stage files on the SQL host. Local installations read them directly; remote installations use the existing relay agent with new staging and file-transfer operations. Keep SQL and PBS credentials on the proxy.
- Restrict staging access to the SQL Server service identity, PBSGui engine/agent, SYSTEM, and administrators. Check available space and folder access before starting.
- Persist completed backups and their metadata until PBS confirms successful snapshot finalization. Retry pending uploads before creating further backups for that database, preserving transaction-log chains across failures and restarts.
- Use unique operation identifiers to match backup files and SQL backup history exactly. Missing metadata or interrupted transfers must prevent snapshot finalization.
- Keep VDI available for restore operations using separately supplied elevated credentials.

## Credential creation and checks

- Add a wizard with instance, editable login name, selected databases, required backup capabilities, staging configuration, and a preview of proposed changes.
- Default to a SQL login with a securely generated password. Grant database-level `CONNECT` and `BACKUP DATABASE`; add `BACKUP LOG` only when transaction-log protection is selected.
- Provide narrowly scoped, certificate-signed metadata procedures for the selected databases. Grant the runtime login execution access to these procedures instead of broad server-state or unrestricted backup-history access.
- Desktop and CLI setup first try the invoking Windows user and display the actual SQL identity. If permissions are insufficient, prompt for temporary Windows or SQL administrator credentials.
- Browser setup requires explicitly entered provisioning credentials; the browser session does not represent a Windows SQL identity. Require HTTPS when submitting these credentials remotely.
- Verify effective provisioning permissions rather than requiring membership in `sysadmin`. Never retain provisioning credentials or use them for scheduled backups.
- Require mixed-mode authentication for generated SQL logins. On Windows-only instances, offer mapping of an existing dedicated Windows account and manual setup instructions; do not automatically enable mixed mode or create domain accounts.
- Preview and explicitly confirm account creation and grants. Never silently overwrite an existing login, reset its password, or adopt an excessively privileged account.
- Save the generated runtime password only in the engine’s credential store. If saving fails after SQL provisioning, report the partial result and provide recovery instructions.
- Warn prominently when backup credentials have `sysadmin`, database ownership, or other excessive privileges. Allow existing credentials to continue working, but recommend creating restricted credentials.

## Interfaces and compatibility

- Add shared provisioning preview/apply operations, database-specific capability checks, staging settings, and separate restore-authentication inputs across IPC, web, CLI, and desktop adapters.
- Share SQL provisioning logic between the invoking-user desktop/CLI path and the engine’s explicitly authenticated browser path.
- Require explicit elevated authentication for SQL restores; do not silently reuse the job’s backup login. Keep restore credentials temporary by default.
- Preserve existing connections, jobs, encryption keys, and snapshots. Missing staging configuration produces an actionable setup requirement, with no automatic fallback to privileged VDI backups.
- Version the IPC and relay protocols together and reject incompatible components clearly.
- Package offline credential-creation instructions and manual SQL scripts with Core 9. Add the feature to the release plan without changing other planned release content.

## Validation and defaults

- Prove full, copy-only, and transaction-log backups succeed with the generated restricted login.
- Prove that login cannot restore databases, administer the server, back up unselected databases, or read application tables.
- Test invoking-user setup, insufficient-permission prompts, Windows-only authentication, existing-login conflicts, partial provisioning, and secret redaction.
- Test upload failures after successful log backups, restart recovery, cancellation, insufficient space, relay disconnects, and staging-path confinement.
- Verify existing and newly staged snapshots restore through separate elevated credentials, including point-in-time recovery.
- Validate Always On and failover behavior, including consistent login SIDs across replicas and provisioning database users on writable primaries.
- Run workspace, browser, Windows packaging, and operational checks. Core 9 release qualification requires a real SQL/PBS backup-and-restore test using restricted credentials.
- Keep the Windows engine’s existing LocalSystem identity for VSS and service compatibility. Reducing its OS privileges is outside this change; routine SQL credentials receive no administrator rights.
