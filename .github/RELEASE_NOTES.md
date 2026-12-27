pbsgui backs up Windows files and Microsoft SQL Server to a Proxmox Backup Server
(PBS), with browse and point-in-time restore.

## Release candidate

This is the candidate build for 0.3.0. It needs a final pass on Windows before
it becomes the release; use v0.2.0 for production until then.

## New in this release

Everything since v0.2.0, including what shipped in the 0.3.0 release candidates.

### File backups

- **File backups no longer fail on open or locked files** (#5, #6). pbsgui takes
  a Volume Shadow Copy (VSS) snapshot and reads the files from it, so locked files
  such as a signed-in user's profile under `C:\Users` are backed up. The snapshot
  is a copy backup, so SQL Server and other VSS writers do not record it as one of
  their backups.
- **Unreadable files are skipped, not fatal.** A file that still cannot be read
  (permission denied, or a OneDrive file that is only in the cloud) is skipped and
  the rest of the backup continues. The run finishes with **warnings**: the job
  card turns amber and names the skipped files, the run log lists them all, and
  notifications report WARNINGS.
- **No more large temp file.** File backups stream straight to PBS instead of
  writing the whole archive to the temp folder first.
- **Weekly and monthly schedules** (#5), for file jobs and for SQL full backups.
  Weekly takes any set of days (for example weekdays at 22:00). Monthly takes a
  day from 1 to 31; a day past the end of a shorter month runs on its last day. A
  run missed while the service was down runs as soon as it is back.

### SQL Server

- **Always On availability groups: log backups no longer get stuck.** With
  point-in-time protection, pbsgui took full backups on the preferred backup
  replica, which SQL Server sets to a secondary by default. A secondary can only
  take copy-only full backups, and those do not start the log chain, so log
  backups could fail with error 4214 indefinitely and the log never truncated
  (`log_reuse_wait_desc = LOG_BACKUP`). Now:
  - Full backups run on the **primary**, as normal full backups.
  - Log backups run on the **preferred backup replica**, as before.
  - When a database has no full backup to start its chain (newly added, or after
    a recovery model change), the primary takes a full at its next log interval,
    even if it is not the preferred replica. A secondary that cannot take its log
    backup for that reason reports a warning, and fails the run if that lasts
    over an hour, so a missing primary setup does not go unnoticed.
  - In a Basic availability group (Standard edition), which allows no backups on
    a secondary, everything runs on the primary.
  - The replica's role is read from SQL Server directly, so a non-readable
    secondary is no longer mistaken for the primary.
- **Log backups start on the first interval.** A new point-in-time job no longer
  waits for its first scheduled full: its first log interval takes a full, then
  log backups follow. A replica whose fulls run on another node takes log
  backups straight away.
- **Read-only databases** under point-in-time protection no longer attempt log
  backups.
- **SQL connections with a Windows account or a SQL login.** The SQL Servers tab
  has a connection form (Add connection, and Edit on a saved one) with a choice of
  the service account, a Windows account (`DOMAIN\user`), or a SQL login, and a
  Test button that runs the readiness checks. Use this for remote instances
  instead of changing the account the pbsgui service runs as.
- **Snapshot group safety.** A SQL job that would write colliding PBS snapshot
  groups (for example two databases whose names reduce to the same id) is refused
  when saved, and the job wizard shows the exact snapshot groups a job will create
  so the per-database naming is clear up front.
- **Fix:** a SQL connection entered as `HOST\MSSQLSERVER` now works as the
  default instance for backup and restore.
- **New Always On guide** ([docs/ALWAYS-ON.md](https://github.com/sol1/pbsgui/blob/main/docs/ALWAYS-ON.md)):
  setting up every replica, what runs where for each plan, checking and changing
  the group's backup preference, reading `log_reuse_wait_desc`, shrinking a log
  once after it grew, and troubleshooting.

### Relay mode

- **Remote SQL Server backup through a relay proxy.** A thin pbsgui agent on the
  SQL Server host runs only the backup device and streams the raw backup over an
  encrypted connection to a separate pbsgui "proxy" machine, which does the
  deduplication, compression, encryption, and upload to PBS. The heavy CPU work
  moves off the database server, so a fleet of SQL Servers can be backed up
  without each one paying that cost during the backup window. Both backup and
  point-in-time restore stream over the relay.

  Setup: on the proxy run `pbsgui-engine relay add-agent <name>` (it prints the
  exact command to run on the SQL host), run that `relay join` command on the SQL
  host, then in the SQL Servers tab route a saved connection through the agent
  with the Relay button. The SQL Servers tab shows each agent's live connection
  status. See [docs/RELAY.md](https://github.com/sol1/pbsgui/blob/main/docs/RELAY.md).

### Security

- **Dependency updates** close every advisory cargo audit reported, including
  SMTP command injection and STARTTLS response injection in the email
  notifier's lettre crate, fixes in h2, rustls, serde_json, and url, and the
  random number generator used for NTLM sign-in to SQL Server.
- **SQL Server connections use the Windows TLS stack (Schannel).** Behaviour is
  unchanged: the server's certificate is still accepted without validation, as
  SQL Server's default self-signed certificate requires.
- **The engine's control pipe fails closed.** If the pipe's security descriptor
  (SYSTEM and Administrators only) cannot be applied, the engine refuses to
  listen instead of falling back to the default descriptor.
- **The configuration directory is secured before anything reads it, or the
  engine does not start.** The folder under `%ProgramData%` and every file in
  it are set to Administrators ownership with a SYSTEM and Administrators only
  ACL on each start, junctions and symbolic links in its place are rejected,
  and if that cannot be done the service stops with an error instead of
  running with a folder an unprivileged account could write to.
- **PBS API responses are bounded.** Metadata responses are capped at 8 MiB,
  connection fields with control characters are rejected, and the token secret
  never appears in an error message.
- **Release pipeline hardening.** GitHub Actions are pinned to specific commits,
  the CI token is read-only, secrets are no longer templated into build
  scripts, and the Tauri CLI is installed from a lockfile.

### Fixes

- A PBS server entered as a bracketed IPv6 address now connects.
- Schedules survive daylight-saving transitions that are not a whole hour. A
  scheduled time that falls in the gap moves forward by the actual size of the
  gap (Lord Howe Island's is 30 minutes), and a run on a skipped civil day is
  no longer dropped.
- **A file edited within the same second as the previous backup is no longer
  skipped.** Change detection compares modification times at nanosecond
  precision. Because the stored fingerprint changed, the first file backup after
  upgrading runs once even if nothing changed.

### Service and installer

- **Signed installers and binaries.** Releases are code-signed by Sol1 Pty Ltd,
  so Windows SmartScreen no longer warns on install.
- **Configuration is never overwritten after a failed load.** Previously, running
  the service as a different Windows account showed empty settings, and saving
  anything then replaced the real configuration. pbsgui now leaves the files
  untouched, refuses changes, and shows an error explaining the cause and how to
  recover (set the service back to Local System).
- **Check for updates from the desktop.** A Check for updates button asks the
  engine to look up newer releases on GitHub and links to the release page.
  Nothing is downloaded or installed, and nothing runs at startup. The service
  needs direct outbound HTTPS to `api.github.com` for this; there is no proxy
  setting yet, so a site behind a proxy sees "could not contact GitHub" and
  updates by hand from the releases page.

## Upgrading

Install over the previous version as usual. The app and the service must be the
same version; the installer updates both. Existing jobs, connections, and secrets
carry over.

## Known limitations

- Relay mode is new in this release. It has been exercised in the lab but not yet
  under production load; try it on a non-production instance first.
- A Windows-account SQL connection signs in with NTLM, so it does not work where
  the domain blocks NTLM.
- Distributed availability groups are not supported yet.
- With Always On or a failover cluster, use the same PBS API token on every node:
  PBS refuses backups into a snapshot group from a token other than its owner.
- Restoring a very old snapshot (one taken before pbsgui stored the database file
  list) under a new name or into a different instance is not supported over the
  relay; restore it under its original name, or run the restore from pbsgui
  installed directly on the SQL host.

Installers are attached below. See the
[README](https://github.com/sol1/pbsgui#install) for which one to choose, plus
setup and upgrade steps.
