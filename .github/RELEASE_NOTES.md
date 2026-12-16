# PBSGui Cormier Core 0.4.0-cormier-core.4

This unsigned fork prerelease fixes form creation over HTTP and adds a standalone web Settings page for PBSGui's own configuration.

## Changes in cormier-core.4

- Fix `TypeError: crypto.randomUUID is not a function` when testing/saving SQL connections over HTTP. PBS connections and the job wizard use the same fix. A cryptographic UUID v4 fallback uses `crypto.getRandomValues`; existing IDs are preserved during editing.
- Add **Settings** in the web navigation for listener IP:port, TLS enforcement, session timeout and optional browser URL restrictions.
- Show saved and running settings separately. Saving stages changes; **Restart web interface** applies them and revokes browser sessions without restarting the backup engine or its jobs.
- Manage certificates separately: choose the automatic machine identity or install a matching PEM certificate/chain and private key. Certificate actions do not turn TLS on/off. Responses show public fingerprints and never expose private keys or the administrator access-key hash.
- Require the active HTTPS interface for private-key uploads. From HTTP, enable TLS with the machine certificate and restart first, or import the pair locally with pbsgui-config. A CA-issued certificate is not required.
- Validate configuration before saving, reject stale revisions and unknown privileged fields, reserve changed ports before disconnecting, and retain/restore a working listener when binding fails. Local configuration remains available for recovery.
- Add frontend form/settings regressions and native tests for port moves, HTTP/HTTPS switching, certificate replacement, session revocation and binding conflicts.

## Using Settings

1. Install/update the Web or All components, sign in, and open **Settings**.
2. Change the listener, TLS enforcement, session timeout or URL restrictions and select **Save settings**.
3. Select **Restart web interface**, then follow the reconnect link and sign in again.
4. For a replacement certificate, use **Settings → Certificates** over the active HTTPS connection, select matching PEM files (up to 256 KiB each), install, then restart separately.

The web host keeps the existing defaults: `0.0.0.0:8079`, TLS off, URL restrictions off. Administrator sign-in remains required. HTTP form creation works without enabling TLS. Private-key uploads deliberately require HTTPS.

Port/firewall policy is separate from the listener configuration. Core 3's `pbsgui-engine port-access --port 8097` still offers Try to enable / Show command; confirm inbound access from another machine. Local `pbsgui-config` remains available for all configuration and recovery.

## Installation and compatibility

Desktop, Web, CLI and All remain available. WebView2 is installed only for Desktop/All. Core 3's local uninstall/full wipe, firewall cleanup and optional WinRM management remain included. Existing saved listener, transport and connection settings are preserved on upgrade.

Windows numeric product/file metadata remains **0.4.0**. Use `pbsgui-engine.exe version` to identify **0.4.0-cormier-core.4**. Older releases may reject fields saved by newer configuration versions; downgrade is not an automatic reverse configuration migration.

This is an unsigned prerelease. HTTP traffic is unencrypted unless TLS is enabled. A machine certificate may produce a browser trust warning. No live server deployment, SQL/PBS change or wipe is performed by publishing the release. Automated checks do not replace live Server Core, PBS/SQL/VSS recovery or reboot qualification.

[Browser settings](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.4/docs/SERVER-CORE.md#browser-settings) | [Installation](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.4/docs/INSTALLATION.md) | [CLI](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.4/docs/CLI.md) | [Security](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.4/docs/SECURITY-VALIDATION.md) | [Wiki](https://github.com/cormierconsulting/pbsgui/wiki)
