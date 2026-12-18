# PBSGui Cormier Core 0.4.0-cormier-core.18

Adds Settings > Outbound TLS certificates > Ignore TLS certificate errors globally.
The setting is persistent, Admin-only and disabled by default. When enabled,
SQL, PBS, Proxmox and outbound relay connections retain encryption but skip
certificate/fingerprint validation. SQL/PBS/Proxmox setup no longer requires
individual certificate acceptance. Discovered SQL endpoints still require approval.
Configuration backups include this setting.

Fixes the metadata certificate principal's missing VIEW ANY DEFINITION permission
for Always On catalog queries. Existing installations can select Repair metadata
helpers in the credential wizard, preview using temporary administrator credentials,
confirm and apply without replacing the backup login/password or saved connection.
The runtime login receives no broad server metadata grants.

Replica selection errors now distinguish reachable but ineligible endpoints from
connection/metadata failures. They include roles, backup preference and individual
endpoint errors, so an unavailable primary is not hidden by a responding secondary.

Checks skipped and CI waiting bypassed at the user's explicit request.

Fixes SQL provisioning error 15118 when creating the metadata signing
certificate. Its generated private-key password previously contained only
lowercase hexadecimal characters. Certificate and backup-login passwords now
retain 256 bits of randomness and include uppercase, lowercase, numeric and
symbol characters. SQL password policy remains enabled. Existing logins,
passwords and certificates are not reset.

Fixes Always On credential creation being blocked by database CONTROL checks on
secondary replicas. Database CONTROL is required on writable primaries; AG
secondaries receive the database user and grants through replication. Each
selected database must have an approved writable primary, and every instance
still requires the temporary provisioning identity to have CONTROL SERVER.
Unavailable/read-only databases and missing writable primaries now have specific
blocker messages. Backup login permissions remain scoped.

This expedited release was requested without local checks or waiting for CI.

Fixes online/offline installer extraction of nested SQL metadata files by creating
each resource's parent directory before writing it. A native NSIS extraction
regression now checks every bundled resource against its source hash.

Restores permanent local Admin sign-in after Proxmox setup. The configuration
console verifies those passwords offline, repairs inherited console input/echo
modes and restores them on Ctrl+C. Elevated local administrators can create or
reset the account with `pbsgui-config local-admin`.

Proxmox certificate trust can be saved/rotated independently of joining, without
recreating the reader credential or role mappings. Bounded provider discovery
and local authentication keep recovery available during provider/certificate failures.

Adds downloadable password-encrypted PBSGui configuration recovery files and
scheduled configuration backup jobs to PBS. Includes settings, jobs, connections,
certificate trust, credentials and encryption keys. Web/desktop and CLI offer
inspection and staged restore; credentials are imported into the destination
engine account. Original schedules resume only when explicitly selected.
See the packaged CONFIGURATION-BACKUP.md guide.

SQL credential setup now prompts to add a discovered Always On replica and trust
its displayed certificate. The prompt shows the server, port, subject, issuer,
validity dates and SHA-256 fingerprint. Accepting adds the endpoint to the same
connection, pins that exact certificate and reruns preview automatically.
Declining keeps credential creation blocked until the replica is reviewed.

Corrects the server-permission check that could report a temporary provisioning
administrator, including sa, as lacking permission and leave Create required
credentials disabled. The same correction applies to readiness and native
metadata access. Routine backups retain the restricted credential model.

Credential setup explains blockers beside the creation button, including existing
login names, missing provisioning permissions, Windows-only authentication and
replicas awaiting approval. A successful preview still requires explicit review
confirmation. Editing the setup invalidates earlier approvals.

Includes Core 13 Proxmox VE sign-in, access-group roles and single-use local admin
recovery, Core 12 service-only packages and same-port HTTP-to-HTTPS redirects,
and Core 11 firewall ownership protection. Installer names include the full
0.4.0-cormier-core.18 version. Fork artifacts are unsigned. Automated fixtures
cover provisioning UI, certificate approval, declined/failed previews and stale
responses; live SQL/PBS provisioning and backup qualification remains separate.
