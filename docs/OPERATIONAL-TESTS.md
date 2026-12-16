# Operational validation

Use PowerShell 7+ to run repeatable checks from the repository. The runner writes
`results.json`, `junit.xml` and per-stage logs under `artifacts/operational/`.
JSON metadata records the source commit, whether that checkout had uncommitted
changes, the platform, and the tested ZIP's SHA-256 for package checks.
Any failed check returns exit code 1. Skips are explicit in both reports; a passing
offline profile does not certify a live PBS/SQL recovery environment.

```powershell
.\scripts\Test-Operational.ps1 -Profile Offline
.\scripts\Test-Operational.ps1 -Profile Package -PackagePath .\dist\pbsgui-server-core-development-windows-x64.zip
```

The first command builds/tests source and needs Rust, the native build prerequisites
and Node.js. The second runs the existing Windows ZIP on Windows and needs no
compiler, browser, installed backup service, PBS server or SQL instance. It starts
only temporary child web hosts on loopback ports. Tests never install/start/stop
machine services by default.

Specify `-OutputDirectory PATH` to choose an evidence directory. Use a fresh directory
for each native package run: extraction refuses to overwrite an existing package
directory. Do not commit reports containing infrastructure names or fixture data.
The repository ignores `artifacts/`.

## Automated scenario catalog

| Stage / scenario | What it proves | State used |
| --- | --- | --- |
| OFF-01 | Rust formatting matches the repository | Source only |
| OFF-02 | Existing PBS protocol/index/blob/crypto tests pass; live tests stay ignored | Local data |
| OFF-03 | Legacy engine/file/store regressions, credential-free PBS discovery, SQL pre-login certificate pins, IPv6 and secret redaction | Temporary files, in-memory credentials, loopback TLS fixtures |
| OFF-04 | Shared core, web authentication/config and CLI subprocess tests pass | Temporary fixtures |
| OFF-05 | Browser transport, HTTP UUID creation, guided PBS forms, explicit SQL certificate acceptance, settings version and firewall copy fallback | Node VM fixtures |
| OFF-06 | CLI executable builds for actual subprocess checks | Debug binaries |
| OFF-07 | Real engine handler, real HTTP host and actual CLI agree on persisted state | Test-only pipe, loopback, temporary stores |
| OFF-08 | Production IPC listener can exchange messages using its normal ACL | Temporary named pipes/Unix sockets |
| OFF-09 | Missing package/live-target inputs return failure and emit failing JSON/JUnit, rather than false success | Local preflight only |
| OFF-10 | Full-version installer naming, component/upgrade guards, PATH/firewall choices, optional WinRM, uninstall/wipe, wrong-host and reparse rejection | Fixture files and mocked destructive APIs; elevated Windows uses a numeric SYSTEM task fixture without vault access |
| OFF-11 | Configuration owner/ACL protection applies to existing files and rejects junction traversal | Elevated Windows, isolated fixture directories |
| OFF-12 | Actual Windows Firewall rule creation, idempotent re-enable and foreign-owner refusal | Elevated disposable Windows; UUID-named temporary rule removed on completion |
| OFF-14 | Managed-service staging root ACLs, no writer delete-root access, unrelated-folder preservation and junction rejection | Elevated disposable Windows; a new private fixture directory only, with injected SQL identity metadata and no SQL database operations |
| PKG-01 | ZIP integrity, executable startup, matching console/browser deployment identity, saved-port firewall command and HTTP/TLS lifecycle | Extracted package and disposable configuration |

OFF-08 needs elevation on Windows because production named pipes permit SYSTEM
and Administrators only. A non-elevated run records that stage as skipped. OFF-07
still exercises the real protocol and engine handler using a randomly named pipe
with the test user's default DACL. Production pipe security is unchanged.

OFF-12 is skipped outside elevated Windows. Its fixture uses an unused ephemeral
port and a UUID rule name, and cleanup runs after successful and failed checks.
Normal tests cover command printing, menu choices, invalid ports, conflicting
actions and backend failures without changing firewall policy. Package checks
print the TCP 8097 command only; they never apply it.

The engine operational scenarios exercise:

1. Archive → compressed blob → optional encryption → decryption → full restore,
   comparing SHA-256 hashes for binary, empty and Unicode-path files.
2. Selective restore, asserting that unselected files are absent.
3. Wrong encryption keys and damaged ciphertext, asserting rejection before extraction.
4. Deterministic archives and metadata change detection; excluded-file edits do not
   cause changes, while same-size edits with distinct subsecond mtimes do.
5. Missing/unreadable source reporting while readable data remains recoverable.
6. A hostile `../outside.txt` tar entry, asserting that extraction never escapes its destination.
7. Concurrent job updates, reload from disk, and preservation of a corrupt signed
   store when a subsequent change is refused.

The cross-interface scenarios use the **real engine handler and real signed-store
logic**, not a simulated job API. Windows credentials are replaced only in the test
build by an in-memory backend. They verify:

- A job created through the CLI is visible through HTTP, and an HTTP edit is
  visible to the CLI.
- An invalid schedule is refused without replacing the prior job definition.
- A script delete without `--yes` is refused; a confirmed delete changes both views.
- A nonexistent job run returns failure without invoking VSS, SQL or PBS.
- Saved PBS secrets stay server-side, survive an update with a blank/absent secret,
  and are removed with their connection.
- Applying saved session settings through the managed web restart revokes old
  sessions, keeps the host process alive and leaves CLI access available before
  and after restart, even when the web host is subsequently stopped.

PKG-01 validates the **native Windows executables from the ZIP**, including:

- SHA-256 sidecar agreement, expected filenames, duplicate/unexpected file rejection.
- Version/startup of all four executables.
- Web configuration creation stores a digest rather than the raw access key;
  `show` displays neither the key nor its digest.
- Unauthenticated API rejection and 503 readiness when the deliberately absent
  test engine cannot be reached.
- Sign-in cookies, authorized API access, cross-origin and malformed-command rejection.
- Logout and session revocation after native process restart.
- TLS using a generated fixture certificate pinned only in the test client;
  negotiated HTTP/2, Secure cookies and authenticated API access.

Fixture certificates are never installed in a Windows trust store. Fixture private
keys are deleted in cleanup. Reports omit generated access-key command output.
Package checks never use the installed web configuration or control real services.

## Live profiles

Live profiles require explicit targets. They are generated for lab/disposable
resources and are **not run by CI or by the default command**. The current local
validation does not claim these tests were executed without supplied PBS/SQL targets.
Read-only checks still contact the selected services and may create a temporary
web login session, which is signed out afterward.

```powershell
.\scripts\Test-Operational.ps1 -Profile LiveReadOnly -BinaryDirectory 'C:\Program Files\PBSGui' -PbsServerId LAB-PBS-ID -SqlConnectionId LAB-SQL-ID
```

| LiveReadOnly stage | Required outcome |
| --- | --- |
| READ-01 | Engine ping and running-job inventory succeed |
| READ-02 | Job/PBS/SQL inventories are readable |
| READ-03 | Selected saved PBS connection test succeeds (skipped if not selected) |
| READ-04 | Selected SQL probe succeeds and readiness contains no failed checks (skipped if not selected) |
| READ-05 | Existing Windows engine service status is readable (skipped when absent) |
| READ-06 | Optional deployed web readiness and authenticated API succeed using normal certificate verification |

For READ-06 add `-WebUrl https://backup.lab.example:8079 -WebAccessKeyFile C:\Private\web-access-key.txt`.
Remote web targets may use HTTP or HTTPS according to the configured enforcement mode. HTTPS still uses normal client certificate validation; no certificate-validation
bypass is used for deployed targets. Run installed engine checks elevated on Windows.

### Live file backup and restore

```powershell
.\scripts\Test-Operational.ps1 -Profile LiveFiles -BinaryDirectory 'C:\Program Files\PBSGui' -PbsServerId LAB-PBS-ID -ExpectedRepository 'user@pbs!token@lab-pbs:8007:disposable'
```

The saved PBS repository must exactly match `-ExpectedRepository`. The scenario
creates a unique `pbsgui-ops-*` manual job/group and disposable source files,
runs the real engine backup, browses its snapshot, restores all files and one
selected file to **new** directories, compares SHA-256 hashes and exact file
counts, checks the exclusion glob, then checks that an unchanged backup is skipped.
It does not alter an existing job, restore over production paths or delete PBS data.

### Live SQL full backup and restore

```powershell
.\scripts\Test-Operational.ps1 -Profile LiveSql -BinaryDirectory 'C:\Program Files\PBSGui' -PbsServerId LAB-PBS-ID -ExpectedRepository 'user@pbs!token@lab-pbs:8007:disposable' -SqlConnectionId LAB-SQL-ID -ExpectedSqlServer 'LABSQL\INSTANCE'
```

In addition to the PBS match, the saved SQL server name must exactly match the
explicit expected server. The scenario needs `sqlcmd`, operator integrated SQL
permissions to create/read the test databases, and a saved engine connection ready
for VDI. It creates a unique `pbsgui_ops_*` source database with known marker rows,
backs it up, restores to a **different unique database name**, and compares the
ordered row JSON, then runs `DBCC CHECKDB` on the restored copy. No existing database name is selected as a restore target.
This qualifies a full restore, **not SQL point-in-time correctness or Always On failover**.

LiveFiles/LiveSql retain their unique manual jobs, PBS groups, local fixtures and
test databases for inspection. `live-resources.json` records generated names,
including SQL names before creation. Clean them up after reviewing the evidence.
There is no automatic remote deletion. No generated job has an automatic schedule.

### Live PBS protocol round trips

Set `PBS_REPOSITORY`, `PBS_PASSWORD` and `PBS_FINGERPRINT` in the environment through
your secret-management process; never put the token secret in a command argument.

```powershell
.\scripts\Test-Operational.ps1 -Profile LivePbs -ExpectedRepository 'user@pbs!token@lab-pbs:8007:disposable'
```

The explicitly selected repository must match the environment. Ignored Rust tests
then verify fixed-image recovery, incremental dynamic dedup recovery, and compressed
encrypted recovery with rejection of a wrong key. Each test writes unique
`pbsgui-ops-*` groups; snapshots are retained. Missing credentials cause failure
when live tests are explicitly selected, rather than a false passing skip.

## Remaining environment qualifications

Use the existing [manual integration checklist](TESTING.md) and record these separately:

- VSS snapshots of locked files, cloud-only placeholders, SQL VSS copy-only behavior.
- SQL point-in-time restore markers before/after target `T`, actual log truncation.
- Availability Group preferred-replica behavior, failover and chain continuity.
- Scheduler wall-clock/weekday/month boundary behavior on the intended server.
- Engine/web service installation, restart under active work, reboot and recovery.
- Actual email/webhook delivery, not merely an accepted API call.
- Optional desktop rendering/tray behavior; the headless suite tests its shared adapter,
  not the Tauri window itself.

## Change-detection regression found by these checks

The new rapid-edit scenario exposed whole-second mtime rounding: same-size edits
inside one second were missed. Fingerprinting now keeps filesystem timestamp
precision. Existing fingerprint state triggers one fresh backup after upgrading.
Change detection remains metadata-based; content changes that deliberately preserve
both file size and modification time are not detectable with this option.

CI runs Offline on Linux and Windows, and Package on Windows, then uploads JSON,
JUnit and stage logs as `operational-reports-*` artifacts. Live profiles are never
scheduled automatically.

## Core 10 account and SQL regressions

The offline profile includes Argon2id account persistence/master creation races,
raw engine role enforcement, access-key-only denial, session revocation and native
SQL staging integrity/path/primary-routing tests. Browser tests exercise master
setup, temporary-credential HTTPS enforcement, explicit SQL provisioning review,
replica scope, secret clearing and pending-upload diagnostics. OFF-13 validates
offline credential-script generation and selected-database grants without executing
SQL. Known LSN gaps and recovery-fork mismatches are rejected before restore starts.

Native package checks start a real isolated foreground engine with a unique pipe,
configuration directory and credential namespace. They bootstrap/sign in through
the packaged CLI, then exercise HTTP and HTTPS/HTTP2, configuration, logout and
restart. Production Windows pipe/ACL/firewall checks run on elevated disposable
GitHub-hosted Windows runners. Local unelevated runs report those checks as skipped.
No live SQL/PBS backup, destructive restore or production server change is implied.
