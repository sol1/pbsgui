# PBSGui configuration backup and recovery

Core 15 can download an encrypted application recovery file and schedule the
same recovery file to a saved PBS server. Backups include settings, jobs, SQL/PBS
connections, account password hashes, saved certificate pins, web TLS identity,
relay configuration, credentials and backup encryption keys. Windows Credential
Manager entries are exported by the engine and restored into the destination
engine account's credential store, so recovery is portable between machines.

Only application Admins can export, inspect, restore or schedule configuration
backups. Browser operations require HTTPS. Recovery files use Argon2id-derived
keys and AES-256-GCM encryption. Keep the recovery password outside PBSGui.
Configuration files are limited to 8 MiB and 2,048 files per recovery archive.
Pending SQL operations, change-detection caches, logs and one-use recovery tokens
are excluded. Keep pending SQL staging files separately until upload/recovery.

## Download a backup

Open **Settings → Application configuration backup**, enter and confirm a recovery
password, then download the `.pbsgui` file. Credentials and keys are encrypted
before they leave the engine; no plaintext credential export is written to disk.

From an elevated terminal:

```powershell
pbsgui-cli --username admin configuration export C:\Backups\pbsconfig.pbsgui
pbsgui-cli --username admin configuration inspect C:\Backups\pbsconfig.pbsgui
```

Application login and recovery passwords are prompted separately. Existing output
files are not overwritten. Automation can use `configuration
--recovery-password-file C:\Protected\recovery-password.txt export ...` with an
appropriately protected password file.

## Schedule copies to PBS

Create a job and select **PBSGui application configuration** as the source. Enter
and confirm its recovery password, select the saved PBS destination and a unique
backup group, then choose the desired schedule. The CLI job wizard offers the same
source. The recovery password is stored only in the engine credential vault.

Configuration backups use their recovery password instead of a separate job
encryption key. This avoids needing an extra key to retrieve the recovery file.
Each snapshot contains `configuration.pbsgui`, available through the normal file
snapshot browser and restore operation. Restore that file to a protected folder,
then inspect/import it. A password change affects future configuration snapshots;
older snapshots still need their original recovery password.

For JSON automation, use `pbsgui-cli configuration schedule --job-file JOB.json`.
The Job document uses `source: {"type":"configuration"}`, a PBS destination,
`encrypted: false`, and a normal manual/daily/weekly/monthly/interval schedule.
The separate recovery password is prompted or read from the protected password file.

## Restore an installation

Install the matching PBSGui package on the recovery machine and sign in as its
local administrator. Under **Settings → Application configuration backup**, choose
the recovery file, enter its password, preview the contents and confirm restoration.
Finish active jobs and pending SQL uploads first.

Alternatively:

```powershell
pbsgui-cli --username admin configuration restore C:\Backups\pbsconfig.pbsgui
Restart-Service pbsgui-engine
Restart-Service pbsgui-web  # if the web service is installed
```

The engine stages the encrypted restore and applies it on startup, before reading
stores or signing keys. It imports the credentials and keys into its own account,
restores the files and rebases web certificate paths to the destination directory.
Sign in with the restored account credentials after restarting the interfaces.
The previous configuration is preserved in `configuration-before-restore.pbsgui`,
encrypted with the supplied recovery password.

By default, jobs restore as manual restore points so a second installation does
not start running the old schedules automatically. Select **Resume original
schedules**, or pass `--resume-schedules`, to restore the schedules and SQL plans
unchanged. Review source paths and destinations before resuming jobs on another
host. Windows service registration and installation choices come from the installer.

## Local administration when Proxmox is unavailable

Saved local Admin passwords remain usable after joining Proxmox. Select **Local
administrator** at web/desktop sign-in or supply the local username to the CLI.
The configuration console verifies local credentials without contacting Proxmox.
Non-Admin local accounts still use Proxmox after joining.

An elevated local administrator can create or reset the permanent app account:

```powershell
pbsgui-config.exe local-admin
pbsgui-config.exe --username admin
```

One-use `admin-token` recovery remains available. To repair the provider's
certificate, preview and accept the replacement under **Users / Authentication**,
then select **Save trusted certificate for existing connection**. This persists
the exact fingerprint without recreating the group-reader credential or roles.
