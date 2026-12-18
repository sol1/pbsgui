# Testing

For the executable test runner, scenario catalog, JSON/JUnit evidence and native
web/CLI package tests, start with [OPERATIONAL-TESTS.md](OPERATIONAL-TESTS.md).
The manual checks below remain the environment qualification pass for VSS,
Always On, scheduler timing, notification delivery and SQL point-in-time recovery.

pbsgui's logic is unit-tested in CI, but its core value (SQL Server backup over
VDI, the PBS protocol against a live server, point-in-time restore) only runs on
Windows against real SQL Server and PBS. This page makes that integration layer a
**repeatable, objective pass** instead of ad-hoc clicking.

## Tiers

1. **Unit tests** - `cargo test --workspace`, run in CI on every push. Cross-platform
   logic: restore-chain selection, data-blob/index wire formats, repository and
   namespace parsing, scheduling, the `BACKUP`/`RESTORE` statement builders.
2. **Windows cross-compile check** - compiles the `cfg(windows)` code from Linux:
   ```
   cargo clippy -p pbsgui-engine --target x86_64-pc-windows-gnu --all-targets -- -D warnings
   cargo check  -p pbsgui        --target x86_64-pc-windows-gnu
   ```
3. **Manual integration pass** (this page) - on Windows + SQL Server + PBS. Run it
   before tagging a release, and record the result (the GUI shows the build
   version + commit in the top bar).
4. **Future: self-hosted Windows CI** - a runner with SQL Server Developer (free)
   and a PBS test instance, running `#[ignore]` integration tests automatically.

## Setup for the manual pass

- The engine service installed and running; a SQL Server with TCP/IP enabled and
  `NT AUTHORITY\SYSTEM` (or your connection's login) in the `sysadmin` role; a PBS
  server with an API token and a datastore (see [DEVELOPERS.md](DEVELOPERS.md)).
- In the GUI: a saved SQL connection and a saved PBS server.
- A test database in **FULL** recovery for the point-in-time scenarios.
- The point-in-time verifier: `scripts/sql-pitr-probe.ps1`.

## Scenario checklist

Record build + date, and pass/fail per row.

### Files

- [ ] Files job to PBS: run, then Browse -> snapshot -> Restore all to a folder; files match.
- [ ] Restore selected files only.
- [ ] Change detection: re-run with nothing changed -> "no changes; skipped".
- [ ] Back up `C:\Users` while signed in: the log shows the VSS snapshot, the run succeeds,
      and `NTUSER.DAT` is in the snapshot (it is locked on the live volume).
- [ ] A file the service cannot read, or a OneDrive cloud-only file: the run finishes with
      **warnings**, the job card names the file, and the rest is backed up.
- [ ] No temp archive appears in `C:\Windows\Temp` during a large file backup.
- [ ] Weekly schedule on today's weekday a few minutes ahead: it runs at that time, not
      before, and the job card shows the days (for example "weekdays 22:00").
- [ ] A SQL Server data folder in a file job: msdb records the VSS backup as copy-only
      (`is_copy_only = 1` in `msdb.dbo.backupset`), so the SQL job's chain is untouched.

### SQL - daily restore points (full only)

- [ ] Wizard guidance: a SIMPLE-recovery DB shows no warning; a FULL-recovery DB warns the log will grow.
- [ ] Run -> a full lands; Browse shows a full restore point with a size.
- [ ] Restore over the original name; data matches.
- [ ] Restore to a new name (`..._restored`); files relocate, data matches.

### SQL - point-in-time

- [ ] Wizard guidance: a SIMPLE-recovery DB is **blocked** with the `ALTER DATABASE ... SET RECOVERY FULL` hint.
- [ ] New job on a database with no full yet: the first log interval takes a full instead
      (run log: "no full backup starts the log chain yet"), then log backups follow.
- [ ] Run once manually -> a full lands; logs then appear on the log interval.
- [ ] The restore view shows full points (with sizes) and a point-in-time window with a log count + total.
- [ ] **Point-in-time correctness** (objective, see below): restore to a chosen moment and verify the data matches that moment.
- [ ] Edge: restore to "latest"; restore to just after the full (before the first log).
- [ ] Log truncation: the DB's log file stops growing once log backups run (`DBCC SQLPERF(LOGSPACE)`).

### SQL - Always On availability group

Needs a two-replica group with pbsgui on both, the same job, backup id, and PBS token
(see [ALWAYS-ON.md](ALWAYS-ON.md)). Start with the default backup preference
(prefer secondary).

- [ ] A database just added to the group (no full yet): within one log interval the
      primary's run log shows "taking a full backup instead of a log backup", and the
      secondary's next log backup succeeds.
- [ ] Full schedule: the primary takes a normal full (`is_copy_only = 0` in
      `msdb.dbo.backupset`); the secondary logs "full backups are taken on the Always On
      primary replica".
- [ ] Log interval: the secondary takes the log backups; the primary logs "not the Always
      On preferred backup replica".
- [ ] `log_reuse_wait_desc` leaves `LOG_BACKUP` after the first log backup, and
      `DBCC SQLPERF(LOGSPACE)` shows the used log space drop.
- [ ] Set `AUTOMATED_BACKUP_PREFERENCE = PRIMARY`: fulls and logs both run on the
      primary; the secondary skips both.
- [ ] Fail over: the new primary takes the next full, the preferred replica keeps taking
      logs, and Browse shows one continuous restore window across the failover.
- [ ] Point-in-time restore to a moment after the failover, from either node.
- [ ] Stop pbsgui on the primary, add a database to the group: the secondary warns
      about the missing chain, then fails the run after an hour.
- [ ] Basic availability group (Standard edition), if available: fulls and logs both run
      on the primary.

### Encryption

- [ ] Encrypted job: generate a key (shown once), back up, then restore -> decrypts transparently.
- [ ] Restore with the key cleared from the credential store -> fails with a clear "encrypted but no key" message.

### Notifications

- [ ] Configure email and a webhook; the per-channel Test buttons succeed.
- [ ] Run a job -> a success notification arrives with the metrics; a forced failure -> a failure notification.

## Objective point-in-time check

"It restored without error" is not enough - verify it restored to the *right
moment*. `scripts/sql-pitr-probe.ps1` writes a timestamped marker row every few
seconds so you have a ground-truth timeline.

1. Start the generator against the live DB while a point-in-time job runs:
   ```
   .\scripts\sql-pitr-probe.ps1 -Server <srv> -Database PbsTestDb -IntervalSeconds 15
   ```
   It prints each marker's UTC time. Let a full and a few logs run. Note a UTC
   time `T` between two markers.
2. In the GUI, restore the database to `T` into a new name (e.g. `PbsTestDb_pit`).
3. Verify against the restored copy:
   ```
   .\scripts\sql-pitr-probe.ps1 -Server <srv> -Database PbsTestDb_pit -Verify -AtUtc "<T>"
   ```
   A correct restore shows the last marker at or just before `T` and
   **`after_target = 0`** (no rows newer than `T`). Any rows after `T` mean the
   chain over- or under-applied logs.
