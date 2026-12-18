# Backup and restore workflows

Use the browser or `pbsgui-cli.exe` to manage the same engine state. The examples
below run in an elevated terminal on the backup server. Substitute saved IDs
shown by the list commands; snapshot times are Unix seconds returned by PBS.

## Connections and a first job

```powershell
pbsgui-cli pbs add
pbsgui-cli pbs list
pbsgui-cli pbs test PBS-ID
pbsgui-cli sql add
pbsgui-cli sql check SQL-ID
pbsgui-cli sql probe SQL-ID
pbsgui-cli jobs create
```

PBS connection setup needs the repository string, certificate fingerprint and
API token secret. SQL setup supports the engine service identity, SQL login,
explicit Windows account or Entra token authentication, plus port, clustering
and relay assignment. Secrets use hidden prompts and stay with the engine.

The job wizard supports files/folders or SQL databases. File jobs target PBS;
SQL jobs can target PBS or a folder. Compression, encryption and the schedule
are job settings. SQL scheduling belongs to the protection plan rather than the
generic file-job schedule.

| SQL plan | Restore outcome |
| --- | --- |
| Point in time | Scheduled fulls plus frequent logs; needs an appropriate recovery model and a valid chain |
| Daily restore points | Restore to each full backup; fulls only |
| Secondary copy | Copy-only fulls alongside another backup tool |

In the browser, **Add folder**, **Add files** and restore destinations accept
paths on the server. They do not upload workstation files. Local paths such as
`C:\Data` and UNC paths such as `\\fileserver\share` need access by the engine's
service identity. For a UNC restore, alternate credentials can be supplied for
that operation.

## Run and monitor

```powershell
pbsgui-cli jobs list
pbsgui-cli jobs run JOB-ID
pbsgui-cli jobs running
pbsgui-cli jobs watch --interval 2
pbsgui-cli jobs cancel JOB-ID
```

Run and restore commands stream progress and a terminal result. Errors produce
a nonzero exit code. Ctrl+C disconnects monitoring; it does not send a cancellation.
Check running jobs before retrying after a network interruption. Requests are
not automatically replayed.

## Restore files

```powershell
pbsgui-cli snapshots list JOB-ID
pbsgui-cli snapshots files JOB-ID --backup-time 1797206400
pbsgui-cli --yes restore files JOB-ID --backup-time 1797206400 --destination C:\Recovered
pbsgui-cli --yes restore files JOB-ID --backup-time 1797206400 --destination C:\Selected --path reports/summary.csv
```

Omit `--path` for a full restore; repeat it for multiple archive entries. Use
the paths returned by the snapshot catalog. Destination folders must be absolute
server paths. Start with a new recovery folder so production files are not overwritten.

For a share requiring a separate identity:

```powershell
pbsgui-cli --yes restore files JOB-ID --backup-time 1797206400 --destination \\fileserver\recovery --destination-user DOMAIN\operator --prompt-secret
```

## Restore SQL

```powershell
pbsgui-cli snapshots list SQL-JOB-ID --database MyDatabase
pbsgui-cli snapshots window SQL-JOB-ID MyDatabase
pbsgui-cli --yes restore sql SQL-JOB-ID MyDatabase --backup-time 1797206400 --target-database MyDatabase_Recovered
pbsgui-cli --yes restore sql SQL-JOB-ID MyDatabase --unix-time 1797210000 --target-database MyDatabase_Recovered --target-connection TARGET-SQL-ID
```

Choose exactly one restore point: `--backup-time` for a full snapshot, or
`--unix-time` for point in time. Instance restores use **WITH REPLACE** and overwrite
an existing target database. The examples use a separate recovery database name.
Cross-instance restores relocate files to the target instance's defaults.

To recover native SQL backup files without applying a database restore:

```powershell
pbsgui-cli --yes restore sql-files SQL-JOB-ID MyDatabase --backup-time 1797206400 --destination C:\SqlRecovery
```

A point-in-time file restore returns the full plus required log chain and replay
instructions. Verify a SQL restore by inspecting the data and running the
appropriate integrity checks; an error-free RESTORE command alone is not enough.
See [operational tests]({{wiki}}/Operational-Testing) and the
[point-in-time marker checklist]({{wiki}}/Manual-Integration-Checklist).

## Encryption keys

The engine exports a raw key only at generation/import time. A later status read
returns its fingerprint. Store the key in a password manager immediately.

```powershell
pbsgui-cli --reveal keys generate JOB-ID
pbsgui-cli keys show JOB-ID
pbsgui-cli --yes keys import JOB-ID --secret-file C:\Private\backup-key.txt
```

Generation requires `--reveal` so the one-time key export is not silently discarded.
The interactive job/key wizard asks for the same acknowledgment. Replacing a key
does not re-encrypt old snapshots: they still require their original key. Deleting
a job also removes its stored encryption key, so preserve a copy before deletion.

## Scriptable definitions

```powershell
pbsgui-cli --json jobs get JOB-ID | Set-Content -Encoding utf8 job.json
pbsgui-cli jobs save --file job.json
```

`save --file` accepts the raw record, while the advanced `request` command accepts
a typed engine request wrapper. Use `--secret-file` or `--prompt-secret` for
credentials rather than command-line password arguments. The
[complete CLI reference]({{wiki}}/CLI-Reference) covers every group and JSON schema.
