# Complete terminal interface


Core 15 retains [local administrator recovery alongside Proxmox sign-in](PROXMOX-AUTH.md)
and adds [encrypted configuration download, scheduled PBS copies and restore](CONFIGURATION-BACKUP.md).
Use `pbsgui-cli admin-token` locally from an elevated terminal to generate a token.
See also [SQL-host backup services](SERVICE.md) and
[native SQL staging, restricted credentials and agent-free Always On](SQL-CREDENTIALS.md).

`pbsgui-cli.exe` is a native console interface to the backup engine. It needs no
browser, WebView2 or web listener. Application authentication is required.
Initial master setup uses the access key; it never grants data access alone. It uses the same protected local
named pipe as the desktop/web clients. Run it from an elevated console on the backup
server; the engine service must be running. Jobs, connections, credentials and
schedules are shared with the web and desktop interfaces.

## Install and launch

The selectable installer offers Desktop, Web, CLI or All. Select CLI, or use the
ZIP installer to install only the backup engine and terminal interface:

```powershell
.\Install-PBSGui.ps1 -Components Cli
& 'C:\Program Files\PBSGui\pbsgui-cli.exe'
```

`Install-ServerCore.ps1 -CliOnly` remains compatible. CLI selection does not install
or configure the web service. It refuses to upgrade an
engine with an active dependent web service; choose Web/All for that upgrade
or stop the web service first. With the web components installed, the CLI's Web menu
opens `pbsgui-config.exe`. Those web configuration commands always use the machine
configuration unless an explicit foreground configuration path is supplied.

Starting the CLI without arguments opens numbered menus:

- Engine status and running jobs.
- Jobs: list/details, create/edit, schedule, run/cancel and browse snapshots.
- PBS connections: add/edit, test, list and delete.
- SQL connections: authentication, instance/port, clustering, relay assignment,
  discovery, database probing and readiness checks.
- Browse/restore files, SQL databases (full or point in time), and native SQL
  backup files. Cross-instance restores and destination-share credentials are supported.
- Encryption keys: fingerprint/status, generation, import and deletion.
- Notifications: success/failure/stall preferences, SMTP and webhook settings/tests.
- Metrics: disabled, Prometheus HTTP endpoint, or exporter textfile.
- Relay agent status, engine service management and web interface configuration.
- Advanced typed JSON requests for the complete engine protocol.

Forms retain current values when Enter is pressed. `-` clears an optional field.
Enter `:back` in a non-secret field to cancel a form. Lists of paths, databases,
exclude globs or email recipients take one entry per line; a blank finishes the
list, an initial blank keeps its previous contents, and an initial `-` clears it.
The job wizard supports file and SQL sources, PBS/folder destinations, compression,
encryption, manual/interval/daily/weekly/monthly schedules and SQL protection plans.
Schedules use the server's local time. All file paths refer to this backup server.

Connection secrets and passwords use hidden prompts. Blank secret input retains
the saved secret. Save confirmations occur after entering the form. Deletes,
key replacement/deletion, service changes and restores have separate confirmations.
SQL instance restores use **WITH REPLACE**, including overwriting an existing target.

## Guided PBS and SQL connections

`pbs add` and `pbs edit ID` default to guided setup: enter host, port, PBS user,
realm and token name separately; preview and explicitly accept the certificate;
enter the hidden token secret; select an accessible datastore and namespace;
then test backup permissions before saving. Verify the fingerprint independently.
An expired or self-signed certificate can be accepted; subsequent connections
must match its fingerprint. The preview sends no token credentials.
Changing the server/token identity requires the token secret again. Advanced
manual repository entry remains available for legacy connections and offline edits.

```powershell
pbsgui-cli pbs certificate pbs.example.internal --port 8007
pbsgui-cli pbs browse PBS-ID
pbsgui-cli pbs browse PBS-ID --datastore backups
pbsgui-cli sql certificate SQL01 --port 1433
```

SQL forms offer **Trust server certificate** with preview and explicit acceptance.
Normal CA/hostname validation remains the default. Acceptance pins the exact
certificate before SQL login; changed certificates fail before credentials are sent.
The trust record is shared with web and desktop connection forms and backup jobs.

## Scriptable commands

### Engine firewall helper

The engine also provides local Windows Firewall management, independently of the
backup CLI's IPC connection:

```powershell
.\pbsgui-engine.exe port-access --port 8097
.\pbsgui-engine.exe port-access --port 8097 --show-command
.\pbsgui-engine.exe port-access --port 8097 --try-enable
```

The interactive command offers **Try to enable**, **Show command** and Cancel.
With redirected input it defaults to printing the command. `--show-command`
never executes PowerShell and can be used without elevation; its output can be
saved as a `.ps1` file. `--try-enable` runs the same rule-management script through
the trusted Windows system PowerShell, requires administrator privileges and
reports failure instead of claiming access was enabled. On failure it prints the
manual command. No UAC dialog or automatic privilege escalation is launched.

The rule allows inbound TCP for the selected port on Domain/Private networks from
any remote address. Public profiles are unchanged. A helper-owned rule is
re-enabled/updated idempotently; an existing rule with another owner marker is
left alone. Without `--port`, the helper reads the web listener port, falling
back to 8079 only if no web configuration exists. Specify the port explicitly
when the protected web configuration is not readable by your current account.

This opens a standalone firewall rule, not a web listener. Use `pbsgui-config`
to change the listener and restart its service, then `pbsgui-config test` to check
it. Confirm inbound access from another computer with
`Test-NetConnection SERVER -Port 8097`. Group Policy/block rules and routing can
still prevent access despite a saved allow rule.

The helper rule is separate from the installer's managed rule and persists across
application upgrades/downgrades. To remove the example rule in elevated PowerShell:

```powershell
Remove-NetFirewallRule -PolicyStore PersistentStore -Name 'PBSGui-Web-Port-8097'
```

### Backup CLI commands

Run `pbsgui-cli --help`, or append `--help` to any command group. Options are also
accepted before the group, for example `pbsgui-cli --json jobs list`.

| Command group | Operations |
| --- | --- |
| `status` | Engine connectivity and currently running jobs |
| `jobs` | `list`, `get ID`, `create`, `edit ID`, `schedule ID`, `save --file FILE`, `delete ID`, `run ID`, `cancel ID`, `running`, `watch` |
| `pbs` | `list`, `get ID`, `add`, `edit ID`, `save --file FILE`, `delete ID`, `test ID`, `certificate HOST [--port N]`, `browse ID [--datastore NAME]` |
| `sql` | `list`, `get ID`, `add`, `edit ID`, `save --file FILE`, `delete ID`, `discover`, `probe ID`, `check ID`, `certificate HOST [--port N]` |
| `snapshots` | `list JOB [--database DB]`, `files JOB --backup-time TIME`, `window JOB DB` |
| `restore` | `files`, `sql`, `sql-files` |
| `keys` | `show JOB`, `generate JOB --reveal`, `import JOB`, `clear JOB` |
| `notifications` | `show`, `configure`, `save --file FILE`, `test email`, `test webhook` |
| `metrics` | `show`, `configure`, `save --file FILE` |
| `relay` | Configured relay agents and live connection status |
| `engine-service` | `install`, `uninstall`, `start`, `stop`, `restart`, `status` |
| `web` | Open the web configuration console; pass through its subcommands/options |
| `request --file FILE` | Advanced typed request from JSON; `-` reads stdin |

Examples:

```powershell
pbsgui-cli status
pbsgui-cli jobs create
pbsgui-cli jobs edit JOB-ID
pbsgui-cli jobs schedule JOB-ID
pbsgui-cli jobs run JOB-ID
pbsgui-cli jobs running
pbsgui-cli jobs watch --interval 2
pbsgui-cli jobs cancel JOB-ID
pbsgui-cli --json jobs get JOB-ID | Set-Content -Encoding utf8 job.json
pbsgui-cli jobs save --file job.json
pbsgui-cli pbs test PBS-ID
pbsgui-cli sql discover --network --target SQL01 --target 192.168.10.0/24
pbsgui-cli sql probe SQL-ID
pbsgui-cli sql check SQL-ID
pbsgui-cli snapshots list JOB-ID
pbsgui-cli snapshots files JOB-ID --backup-time 1797206400
pbsgui-cli snapshots window SQL-JOB-ID MyDatabase
pbsgui-cli --yes restore files JOB-ID --backup-time 1797206400 --destination C:\Recovered --path reports/summary.csv
pbsgui-cli --yes restore sql SQL-JOB-ID MyDatabase --unix-time 1797210000 --target-database MyDatabase_Recovered --target-connection TARGET-SQL-ID
pbsgui-cli --yes restore sql-files SQL-JOB-ID MyDatabase --backup-time 1797206400 --destination C:\SqlRecovery
pbsgui-cli --yes jobs delete JOB-ID
pbsgui-cli notifications test email
pbsgui-cli engine-service status
pbsgui-cli web show
pbsgui-cli web service restart
```

Each SQL restore requires exactly one of `--backup-time` (a full snapshot) or
`--unix-time` (point in time). Timestamps are positive Unix seconds from snapshot
or restore-window output. File restores require `--backup-time`; repeat `--path`
to select files or omit it to restore the entire archive.

`--json` emits one compact JSON object per reply, including streamed progress and
completion. `jobs get`, `pbs get` and `sql get` instead emit the selected record
object directly, suitable for subsequent `save --file`. Guided forms and service/
web consoles use text output and reject `--json`. Ordinary errors go to stderr;
engine error/failure replies also appear in the reply stream. Exit code 0 means
success; nonzero means invalid input, failed/refused operation, timeout, interrupted
monitoring or engine failure. Help and version exit successfully.

`--yes` is mandatory for destructive operations in scripts; interactive terminal
commands otherwise ask for confirmation. This applies to advanced JSON requests
too. Requests are never automatically replayed. `--timeout SECONDS` overrides the
30-second request default (24 hours for backup/restore). `--socket NAME` selects
an alternate local engine pipe. Service commands still manage the standard machine
service. Ctrl+C during a run disconnects monitoring without sending cancellation;
use `jobs cancel` explicitly. Check `jobs running` before retrying after a disconnect.
Ctrl+C between polls exits `jobs watch` successfully.

## JSON input and secrets

`save --file` takes the raw `Job`, `PbsServer`, `SqlConnection`,
`NotificationSettings` or `MetricsSettings` object, without a request wrapper.
Use a guided form to create the record, then `get`/`show` to inspect its schema.
For notifications and metrics, `show --json` returns a reply wrapper: use its
`settings` property as the input to `save`. Advanced `request` uses the full
engine request schema, including the `request` discriminator.

Example file backup job:

```json
{
  "id": "nightly-files",
  "name": "Nightly files",
  "source": {
    "type": "files",
    "sources": ["C:\\Data"],
    "excludes": ["*.tmp"],
    "change_detection": true
  },
  "destination": {
    "type": "pbs",
    "server_id": "existing-pbs-id",
    "backup_id": "nightly-files"
  },
  "schedule": { "kind": "daily", "hour": 2, "minute": 0 },
  "compress": true,
  "encrypted": false
}
```

Passwords, tokens and imported keys are not command-line arguments. PBS/SQL `save`
and `test`/`probe`/`check` accept `--prompt-secret` or `--secret-file FILE`; the
options are mutually exclusive. Omit both to retain/use the engine's saved secret.
Destination credentials use `--destination-user USER` plus one of those secret
options. Importing a key requires a secret input. `--secret-file -` reads stdin.
Files are UTF-8 with a single nonempty line; trailing CR/LF is removed, spaces are
preserved. Protect secret files with a suitable Windows ACL or Unix permissions.
Do not put secrets in reusable job/connection JSON or share shell transcripts
containing them. A stream can supply only one stdin input per invocation.

```powershell
pbsgui-cli pbs save --file pbs.json --prompt-secret
pbsgui-cli sql save --file sql.json --secret-file C:\Private\sql-password.txt
pbsgui-cli --yes restore files JOB-ID --backup-time 1797206400 --destination \\fileserver\recovery --destination-user DOMAIN\operator --prompt-secret
pbsgui-cli notifications save --file notifications.json --smtp-password-file C:\Private\smtp.txt --webhook-url-file C:\Private\webhook.txt
pbsgui-cli --yes keys import JOB-ID --secret-file C:\Private\backup-key.txt
'{"request":"list_running"}' | pbsgui-cli --json request --file -
```

Encryption keys are redacted by default. **The engine exports a raw key only when
it is generated/imported.** `keys show` returns only its fingerprint, even with
`--reveal`. Generation therefore requires `--reveal`, and the interactive wizard
asks you to copy the new key immediately. Store it in a password manager before
continuing. Losing it makes old backups unrecoverable. Key replacement does not
re-encrypt existing backups, which still need their original key.

```powershell
pbsgui-cli --reveal keys generate JOB-ID
pbsgui-cli keys show JOB-ID
```

The CLI never displays supplied connection secrets or raw request bodies. JSON
parse errors report location/schema failure without reproducing input values.
Human engine messages have terminal control characters removed. Advanced JSON
requests can carry secrets, so protect those input files too.

## Build and checks

```powershell
cargo build --locked -p pbsgui-cli
cargo test --locked -p pbsgui-cli
cargo clippy --locked -p pbsgui-cli --all-targets -- -D warnings
powershell -File scripts/build-server-core.ps1 -Version development
```

CLI tests exercise actual CLI subprocesses against isolated mock IPC engines,
including a guided job creation, streamed success/failure, interrupted replies,
confirmation guards, secret inputs and once-only key export. They do not execute
real backups, overwrite databases or change machine services. Validate those
operations on the intended Windows Server Core/PBS/SQL environment before production.

## Restricted SQL provisioning

`sql credentials CONNECTION_ID` guides staging, selected databases, invoking-user
SQL identity, optional temporary credentials, replica review and explicit apply.
`sql credentials --plan plan.json [--provision temporary.json]` previews a typed
SqlProvisionPlan. Add `--apply` and confirm (or `--yes`) only after reviewing.
Temporary JSON files contain passwords: protect them, never commit them, and
remove them after use. Omit --provision to try the invoking Windows identity.
`sql pending` lists durable uploads; `sql readiness ID --database NAME` checks setup.
`sql certificate HOST --port PORT` previews without submitting credentials.

`restore sql` now requires `--restore-username`; add `--restore-windows` for a
Windows account. Its separate temporary password is prompted or read from
`--restore-password-file`. The saved backup login is never reused for restores.

`pbsgui-cli bootstrap-key` creates/shows the initial key locally while unclaimed.
`pbsgui-config check-config` validates local service configuration for installer
preflight and returns no application data; settings/data commands require sign-in.
Foreground engine instances may use `serve --data-directory ABSOLUTE_PATH --socket UNIQUE_NAME`;
their OS credential namespace is isolated from the installed service.

## Backup service management

```powershell
pbsgui-cli services list
pbsgui-cli services setup
pbsgui-cli services show DB01
pbsgui-cli services configure DB01 --writer 'DOMAIN\SqlServiceAccount'
pbsgui-cli services unlink DB01
```

The interactive Relay/Backup services menu offers the same setup/status/config
operations. Enrollment is Admin-only. The browser/desktop wizard downloads a
private file directly. For explicit CLI export, use `--reveal --json services
enroll DB01 --controller manager:8317` and save only `view.enrollment` from the
reply to a private JSON file. Without `--reveal`, credential output is redacted.
Unlink revokes controller access without remotely uninstalling or deleting data.
