# Proxmox VE sign-in

Core 13 lets Proxmox VE authenticate PBSGui users. This is an application connection,
not a Windows domain join. SQL service identities, SQL backup credentials and PBS
API tokens keep their separate purposes.

## Connect an installation

1. Enable HTTPS in `pbsgui-config`; the automatic machine certificate is sufficient.
   Web sign-in and root setup will not transmit Proxmox credentials over HTTP.
2. Sign in as an existing PBSGui Admin, or generate a recovery token locally from an
   elevated terminal: `pbsgui-config admin-token` or `pbsgui-cli admin-token`.
   Refresh the login page and use username `admin` with that token.
3. Open **Users / Authentication → Connect to Proxmox VE**. Enter the HTTPS origin,
   such as `https://pve.example:8006`. Preview the certificate, compare its SHA-256
   fingerprint with a trusted source, and explicitly accept it.
4. Authenticate as `root@pam`. If Proxmox requests MFA, complete it; a partial MFA
   ticket cannot finish setup. An already fully authenticated root Proxmox session
   ticket can be used in place of the root password.
5. Setup creates the Proxmox group **`PBS-SQL-Backup`**, with description **PBS SQL
   Backup**. Proxmox group IDs cannot contain spaces. Existing group membership is
   preserved, and `root@pam` is added without removing its other groups.
6. Sign in through Proxmox as `root@pam`. Add people to `PBS-SQL-Backup` in Proxmox,
   then assign their PBSGui roles under **Users / Authentication**.

The root password and root authentication ticket are not saved. Setup creates a
unique passwordless `pbsgui-auth-…@pve` service principal with `PVEAuditor` scoped
only to `/access/groups/PBS-SQL-Backup`. Its API token can read that group's
membership and is stored in the controller engine's Windows credential vault.
It receives no VM, storage, node, backup or group-write privileges. No permission
is granted to the access group on Proxmox infrastructure itself.

## Realms and application permissions

PBSGui offers the realms returned by Proxmox. PAM, PVE internal, LDAP and AD
passwords are verified by Proxmox, never by a local PBSGui password store. Enter
`user@realm`, or select a realm and enter the username. For TOTP/recovery challenges,
enter `totp:123456` or `recovery:CODE` as requested by Proxmox.

OpenID browser sign-in redirects to the identity provider through Proxmox. Add the
PBSGui HTTPS origin as an allowed redirect URI in the existing OpenID client.
The browser binds the returned state to a ten-minute, single-use sign-in flow.

Browser-bound security-key authentication must complete at the identity
provider/Proxmox origin. For desktop/CLI OpenID or security-key sign-in, use the resulting fully authenticated
Proxmox session ticket in PBSGui's password field with the matching `user@realm`.
PBSGui verifies the ticket with Proxmox; it does not bypass MFA or host a security
key ceremony under the wrong origin. The web GUI provides a Sign in with OpenID button for OpenID realms.
Keep tickets private: they are bearer credentials and must not be pasted into
logs, command arguments, screenshots or support requests.

Every sign-in requires membership in `PBS-SQL-Backup`. Unmapped members receive
**Read-only** access. PBSGui role mappings are separate from Proxmox infrastructure
roles: **Config** edits settings, connections, jobs and schedules; **Admin** runs
backups/restores and manages authentication and roles. Config-edited schedules
continue to run automatically. Initial setup explicitly maps `root@pam` to Admin.
At least one Admin mapping is retained. Role changes revoke Proxmox app sessions.

Each protected engine request revalidates the Proxmox ticket and current access
group membership. Removed/disabled users and unavailable providers fail closed;
there is no cached-password fallback. A running backup is not canceled merely
because its operator's session expires. Proxmox/IdP group synchronization must
preserve membership in the access group; review OpenID group-overwrite and
LDAP/AD synchronization settings if a user loses membership during login.

## Local admin recovery

Run locally in an elevated Administrator terminal:

```powershell
pbsgui-config admin-token
# Equivalent commands:
pbsgui-cli admin-token
pbsgui-engine admin-token
```

The token is displayed once, expires after ten minutes and permits exactly one
successful sign-in as `admin`. Only its SHA-256 hash is stored in the protected
machine configuration. Concurrent sign-in attempts cannot reuse it. The resulting
Admin session follows the configured session duration. Generating a new token
invalidates the old token and any previous recovery session. Tokens cannot be
generated remotely through the web or application API.

Core 15 keeps saved local Admin passwords and sessions available after joining.
Select Local administrator in the web/desktop realm picker, or enter its bare
username in the CLI. `pbsgui-config` verifies local accounts without contacting
Proxmox and works while the engine is stopped. Non-Admin local accounts use
Proxmox after joining; initial-key bootstrap remains unavailable after joining.
An elevated local administrator can run `pbsgui-config local-admin` to create or
reset a permanent local Admin. One-use recovery tokens remain supported.

Accepted certificate fingerprints are stored in the protected machine policy.
To rotate one, sign in with a local Admin, preview/accept the replacement under
Users / Authentication and select **Save trusted certificate for existing
connection**. The endpoint, reader credential and role mappings are preserved.
The CLI provides `proxmox trust ENDPOINT --sha256 FINGERPRINT`. Certificate changes
are never accepted silently. Provider discovery is bounded so an unavailable
provider cannot indefinitely hold the local sign-in screen.

See [configuration backup and recovery](CONFIGURATION-BACKUP.md) to download or
schedule encrypted recovery copies of the machine policy, credentials and keys.

## CLI

```powershell
pbsgui-cli --username admin proxmox preview https://pve.example:8006
pbsgui-cli --username admin proxmox join https://pve.example:8006 --sha256 HEX_FINGERPRINT
pbsgui-cli --username root@pam proxmox show
pbsgui-cli --username root@pam proxmox role user@realm config
pbsgui-cli --username user@realm status
```

Passwords/tokens are prompted; `--password-file` also supports a private file for
application sign-in. Each CLI invocation signs in separately, so generate a fresh
recovery token for each invocation that uses local `admin`. The join command asks
for root credentials separately. Protect and delete temporary credential files.

Rejoining creates a fresh scoped reader identity. Review and remove the former
`pbsgui-auth-…@pve` identity in Proxmox once the replacement works. Local uninstall
removes local configuration only when full wipe is selected; it does not delete
Proxmox users, groups, ACLs or tokens.

Automated checks use a disposable pinned TLS mock of the Proxmox API. Live realm,
MFA, directory synchronization and production access qualification require a
separate designated environment; they are not implied by offline tests.
