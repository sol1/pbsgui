# PBSGui Cormier Core 0.4.0-cormier-core.13

Connect PBSGui sign-in to Proxmox VE users and realms. Setup requires root@pam,
previews/pins the Proxmox TLS certificate, creates the PBS-SQL-Backup access group
(description: PBS SQL Backup), and provisions a read-only group reader. Root
passwords and root tickets are not saved.

Group members receive Read-only access unless explicitly mapped to Config or
Admin. Root is the initial Admin. Protected requests verify tickets and current
group membership with Proxmox; local password sessions stop working after joining.
Web, desktop, CLI and configuration-console sign-in share this policy.

Local admin recovery uses only a CLI-generated token, valid for ten minutes and
one successful sign-in. Generate it from an elevated local terminal using
pbsgui-config admin-token, pbsgui-cli admin-token or pbsgui-engine admin-token.
Rotation revokes the previous recovery session. Only the token hash is saved.

Proxmox passwords and TOTP/recovery challenges are supported. Web sign-in also
supports OpenID redirects. Desktop/CLI OpenID and browser-bound security-key
sign-in can use a fully authenticated Proxmox session ticket. Web Proxmox sign-in
and setup require HTTPS. See the Proxmox sign-in
guide for setup, roles, realm synchronization and token handling.

Includes Core 12 service-only packages and same-port HTTP-to-HTTPS redirects,
and Core 11's firewall ownership protection. Installer names include the full
0.4.0-cormier-core.13 version. Fork artifacts are unsigned. Live Proxmox, SQL and
PBS qualification remains separate from automated fixtures.