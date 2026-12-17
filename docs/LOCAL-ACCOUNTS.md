# Application accounts

In local-password mode, web, desktop and CLI require a PBSGui username and password. Windows pipe
permissions remain an additional restriction. The engine service and saved
scheduler continue unattended; user sessions authorize interactive operations.

Core 13 can instead use [Proxmox VE users and realms](PROXMOX-AUTH.md). Core 15
retains saved local Admin passwords after joining, including when Proxmox or its
certificate is unavailable. Non-Admin local accounts use Proxmox after joining.
One-use `admin-token` recovery remains available. An elevated local administrator
can create/reset a permanent account with `pbsgui-config local-admin`.

On first use, enter the existing access key, then create the master administrator.
The key alone cannot open application data. For a CLI-only installation or a lost
unclaimed key, run `pbsgui-config bootstrap-key` locally as an administrator (or
the CLI bootstrap prompt). This operation works only before the first account
exists. An upgrade retains the existing access-key hash; it does not create a
default username/password or erase jobs, secrets or encryption keys.

| Role | Permissions |
| --- | --- |
| Admin | All settings, connections and jobs; manual backups/restores; user management |
| Config | Edit settings, connections, jobs and schedules; SQL credential provisioning |
| Read-only | View application data, readiness/status and pending uploads |

Config schedule changes run automatically on the saved schedule. No administrator
approval is required. Manual run, cancel and restore operations require Admin.
Every role can change its own password. Read-only users cannot test notifications
or perform configuration changes. User management is Admin-only.

Use the account controls in the header, or:

```powershell
pbsgui-cli users list
pbsgui-cli users save operator --role config --prompt-password
pbsgui-cli users save auditor --role read-only --prompt-password
pbsgui-cli password
```

Noninteractive CLI/config commands accept `--username` and `--password-file`;
protect that file with Windows ACLs and remove it when no longer needed. Passwords
and application session tokens are not accepted in command arguments. Initial
CLI setup also supports `--access-key-file`. The CLI prompts for missing secrets.

Passwords use salted Argon2id hashes in the protected machine account store.
Sessions expire according to the configured session minutes and are revoked by
password/role changes, disabling/deleting a user, logout or engine restart. The
master cannot be disabled, deleted or demoted. There must always be an enabled
administrator. Back up the protected machine configuration together with the
machine's existing secret-store recovery material; hashes are not passwords.

`pbsgui-config` uses the same account store and role rules locally, including when
the engine is stopped. Service/access-key administration requires Admin. Initial
service installation/key creation remains a local OS-administrator bootstrap step.
The web host can be configured over HTTP by default; enable TLS before submitting
temporary SQL provisioning/restore passwords through the browser. Certificate
installation remains a separate Settings/configuration step.

Core 9 is an expedited test release. Normal verification and security scans are
deferred to Core 10. No claim of live SQL/PBS qualification is implied.
