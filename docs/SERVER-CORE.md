# Web interface on Windows Server Core


Core 15 supports [Proxmox VE sign-in with independent local administration](PROXMOX-AUTH.md)
and [encrypted application configuration backup and recovery](CONFIGURATION-BACKUP.md).
Use `pbsgui-config admin-token` locally from an elevated terminal to generate a token.
See also [SQL-host backup services](SERVICE.md) and
[native SQL staging, restricted credentials and agent-free Always On](SQL-CREDENTIALS.md).

For local inventory, uninstall/full wipe and optional WinRM setup/diagnostics,
see [installation and maintenance](INSTALLATION.md#local-maintenance-and-full-wipe).
These operations run locally without a WinRM connection.

This fork adds a standalone web host and console configuration application. The
default Cargo build produces the engine, web and full CLI applications; Tauri remains an
optional desktop client. The headless package needs no desktop shell, WebView2,
IIS, Node.js or .NET runtime on the server. Use a browser on an administrator's
workstation. Target: x64 Windows Server 2019/2022/2025, including Core installations.
Actual Server Core installation, VSS and SQL VDI must be validated on your server
before using this fork for production backups.

## Install

Extract `pbsgui-server-core-*-windows-x64.zip` into a temporary directory. From an
elevated Windows PowerShell console in that directory:

```powershell
.\Install-ServerCore.ps1 -Components Web
```

Without `-Components`, the console offers Original Desktop, Web, CLI or All.
The Server Core ZIP supplies Web/CLI; Desktop/All require the unified Windows
package and Windows Desktop Experience. See [INSTALLATION.md](INSTALLATION.md).

The Web selection installs binaries into `C:\Program Files\PBSGui`, registers the existing
backup engine and the new `pbsgui-web` service, and starts them. On first install,
the console configuration menu opens. Record the administrator access key shown
once, configure the listener, and exit the menu to finish installation. The
initial listener is `0.0.0.0:8079`, with HTTP and TLS enforcement **off**.
Open `http://SERVER-IP:8079` from a workstation when the firewall permits it.
Any valid hostname/IP and request Origin are accepted by default; a public URL
is an optional hint. Administrator sign-in is still required. Existing listener
addresses are preserved on upgrade; set `--listen 0.0.0.0:8079` to change one.

For full backup management from a terminal, launch `pbsgui-cli.exe`. It provides
guided menus and scriptable commands without the web listener. To install only the
engine and CLI, use `Install-ServerCore.ps1 -Components Cli` (`-CliOnly` remains an
alias). Web selection includes the configuration console; All includes every
interface. See [CLI.md](CLI.md).

The services use LocalSystem. The web service depends on `pbsgui-engine`; stopping
or restarting the web service does not stop scheduled backups. Updating the engine
does stop it: perform package upgrades outside an active backup/restore window.
The installer preserves `%ProgramData%\pbsgui` and rejects migration from a service
registered at a different binary location until you explicitly choose that location
or remove the old service. It never deletes backup configuration or stored secrets.
The installer asks about system PATH and a scoped web firewall rule; both are
optional. `-AddToPath -OpenFirewall` supplies the choices for unattended setup.

## Add a PBS server

In web or desktop **PBS servers**, guided setup is the default. Enter the friendly
name, server hostname/IP, port (8007 by default), PBS user, realm and API token
name in separate fields. Use **Preview certificate**, compare the SHA-256
fingerprint with the server through a trusted channel, then **Accept this
certificate**. Preview does not send API credentials. Self-signed, expired and
hostname-mismatched certificates can be accepted; subsequent connections must
match the accepted fingerprint.

Enter the token secret and **Connect and load destinations**. Choose an accessible
datastore and optional namespace, then **Test and save server**. PBSGui constructs
the repository automatically and verifies effective Datastore.Backup permission
before saving. If namespace discovery is unavailable, use manual destination
names and test them. No additional audit/admin privilege is required to list
destinations already accessible to the token.

Editing a saved connection retains its pin and secret. Changing its server,
port or token identity requires the secret again. **Advanced** retains the full
repository-string/fingerprint form for manual or legacy connections. The same
guided workflow is available in `pbsgui-cli pbs add` and `pbs edit ID`.

## Console management

Core 6 shows the full deployment version and source commit at console startup,
in **Show settings**, and in web **Settings**. Release filenames carry the full
fork version too; Windows' numeric product metadata alone cannot distinguish
Core releases.

The console menu offers **Show configured-port firewall command** and **Try to
enable configured port**. Web Settings offers the same command with a Copy button
and identifies the target server. The scriptable commands are:

```powershell
pbsgui-config firewall --show-command
pbsgui-config firewall --try-enable
```

Showing a command does not change firewall policy. If automatic setup fails,
copy the command and run it in elevated PowerShell on the indicated server.
The exact manual template uses the saved listener port in both positions:

```powershell
New-NetFirewallRule -DisplayName 'PBSGui web {ConfiguredPort}' -Direction Inbound -Protocol TCP -LocalPort {ConfiguredPort} -Action Allow
```

Automatic setup uses the engine's owned Domain/Private rule. The manual command
above uses Windows' default profiles. Confirm remote access separately with
`Test-NetConnection SERVER -Port PORT`; a local check cannot prove inbound access.

```powershell
& 'C:\Program Files\PBSGui\pbsgui-config.exe'
```

The menu edits listener IP/port, optional browser URL, TLS enforcement, optional
URL restrictions, session timeout and engine socket. Separate entries install a
certificate, select the automatic machine identity and show its fingerprint.
It also tests the running listener or preflight port availability, rotates the
access key and manages the Windows web service.
Settings are stored in `%ProgramData%\pbsgui\web.json`, protected by the existing
SYSTEM/Administrators directory ACL. Run the console elevated. Only a SHA-256
digest of the generated 256-bit access key is stored. `show` never prints that
digest or key. Certificate private keys must also be readable only by SYSTEM and
Administrators. Keep `pbsgui-config.exe` and `pbsgui-web.exe` together.

Changes apply on web service restart. Key rotation plus restart revokes every
existing browser session. Disabling the listener requires stopping or restarting
the service. The console remains available even when the web interface is disabled.

For scripted administration:

```powershell
cd 'C:\Program Files\PBSGui'
.\pbsgui-config.exe set --listen 0.0.0.0:8079 --enforce-tls false
.\pbsgui-config.exe service restart
.\pbsgui-config.exe show
.\pbsgui-config.exe test --json
```

HTTP sends web credentials and administration traffic without transport encryption.
To switch to HTTPS, no certificate installation is required first:

```powershell
.\pbsgui-config.exe set --enforce-tls true
.\pbsgui-config.exe service restart
.\pbsgui-config.exe certificate show
```

HTTPS automatically generates a persistent self-signed machine certificate under
`%ProgramData%\pbsgui\web-tls` on first startup. This is an application-owned
machine identity, not an automatically selected Windows certificate-store entry.
Its private key inherits the protected machine configuration ACL; Unix development
builds use a private directory and key permissions. It is reused across restarts.
Browsers can show a trust warning until this identity is trusted or replaced.
TLS on serves HTTPS only on the configured port; TLS off serves HTTP only, even
when a replacement certificate has already been installed.

Certificate installation is a separate step. The PEM pair is validated (including
key matching), copied into protected configuration storage, then selected atomically:

```powershell
.\pbsgui-config.exe certificate install --certificate C:\Certificates\backup.pem --private-key C:\Certificates\backup-key.pem
.\pbsgui-config.exe service restart
# To return to the machine identity:
.\pbsgui-config.exe certificate machine
```

Installing or changing a certificate does not turn TLS on or off. Old HTTPS
configurations remain HTTPS on upgrade; explicitly setting enforcement off is
honored even with a certificate installed. Use a hostname-matching certificate
trusted by the browser when you want browser access without trust warnings.

Optional URL filtering can be enabled explicitly. Only in this mode must the URL
be an origin without a trailing slash, have the listener's port and match its
HTTP/HTTPS mode; Host/HTTP2 authority and Origin are then checked against it:

```powershell
.\pbsgui-config.exe set --public-url https://backup.example.internal:8079 --restrict-public-url true
.\pbsgui-config.exe set --restrict-public-url false
```

Without URL filtering, arbitrary Host/Origin values and absent Origin headers
are accepted. Authentication, same-site cookies, request schema validation and
the application header on state-changing requests still apply. Browser CORS
permissions are not opened to unrelated sites.

The installer can create a scoped firewall rule when you approve its question.
It uses the listener's actual port, independently of the optional browser URL.
Otherwise add a rule restricted to your administration subnet, for example:

```powershell
New-NetFirewallRule -DisplayName 'PBSGui web management' -Direction Inbound -Protocol TCP -LocalPort 8079 -RemoteAddress 192.168.10.0/24 -Profile Domain,Private -Action Allow
```

For an interactive **Try to enable / Show command** choice, use the engine's
standalone helper. The example permits Domain/Private traffic from any remote
address; it does not change the listener binding or start services:

```powershell
.\pbsgui-engine.exe port-access --port 8097
# Or print only / try automatically:
.\pbsgui-engine.exe port-access --port 8097 --show-command
.\pbsgui-engine.exe port-access --port 8097 --try-enable
```

Automatic changes require elevation. Printed commands need no elevation and can
be saved for an administrator. See [CLI.md](CLI.md#engine-firewall-helper) for rule
ownership, persistence, removal and failure behavior.

Open `http://SERVER-IP:8079` or `https://SERVER-IP:8079` according to the configured
TLS mode and sign in with the generated access key. Browser sessions use HttpOnly, SameSite=Strict cookies
(Secure under HTTPS), expire after the configured interval, and are lost on restart.
Sign-in is limited to ten attempts per minute across the host. The access key grants
full backup administrator access, including restores and encryption key export;
there are no individual user accounts or per-user roles in this fork.

### Configuration and network diagnostics

```powershell
.\pbsgui-config.exe test --preflight       # Validate configuration/certificates and check bind availability before start
.\pbsgui-config.exe test                   # TCP reachability, PBSGui health and configured HTTP/TLS transport
.\pbsgui-config.exe test --require-engine  # Also require engine readiness
.\pbsgui-config.exe test --host SERVER-IP --timeout-seconds 3 --json
```

The test exits nonzero on a required failure. It distinguishes a closed port,
occupied bind address, listening non-PBSGui service, transport mismatch and wrong
TLS certificate. HTTPS diagnostics pin the selected local certificate and verify
handshake signatures, so the machine certificate needs no CA or hostname match.
Diagnostics do not install certificates or modify firewall rules. Engine readiness
is a warning unless `--require-engine` is given. A local success does not prove
inbound firewall/routing access: run `Test-NetConnection SERVER-IP -Port 8079`
from another Windows machine to check that path.

## Browser settings

Open **Settings** in the web interface to configure its listener IP:port, TLS
enforcement, session timeout (1–1440 minutes), optional browser URL and URL
restriction. The page shows the running values separately from saved values.
**Save settings** validates and stages the changes; **Restart web interface**
applies them and ends existing browser sessions. The backup engine and its jobs
continue running. Sign in again using the administrator access key. The page
provides a reconnect link for the new HTTP/HTTPS address and port.

The defaults remain HTTP on `0.0.0.0:8079`, TLS off and URL restrictions off.
Creating SQL/PBS connections and jobs works over HTTP even when the browser's
`crypto.randomUUID` API is unavailable. IDs use cryptographic random bytes as
the fallback; existing connection/job IDs are retained when editing.

Certificates are managed separately in **Settings → Certificates**. Choose the
automatic machine certificate, or install a matching PEM certificate/chain and
private key (up to 256 KiB each). Selection/installation leaves TLS enforcement
unchanged and takes effect after a restart. The page shows the certificate's
public SHA-256 fingerprint; it never returns the private key or administrator
access-key hash.

Private-key uploads require the **active HTTPS interface**. To replace a
certificate when using HTTP, enable TLS, save and restart with the automatic
machine certificate first; then reconnect using HTTPS and install the PEM pair.
A CA-issued certificate is not required. Alternatively, use the local
`pbsgui-config certificate install` command while remaining on HTTP. File fields
are cleared after upload attempts and are not stored in browser storage.

Changed-port restarts reserve the new listener before disconnecting the old one.
Occupied/unavailable addresses are rejected while the old listener stays up.
If an IP change on the same port needs a rebind and it fails, the host attempts
to restore the previous listener and reports the error with settings still
pending. Keep local `pbsgui-config` access available for recovery. Firewall rules
are independent: adjust inbound access for a changed port using the engine's
port-access helper, and verify it from another machine.

**Test active listener** runs the existing transport/port/engine checks. It
cannot establish remote firewall/routing reachability. Stale browser saves are
rejected rather than silently overwriting settings changed by another client.
Desktop users retain the local configuration console; this Settings page belongs
to the standalone web host.

## Browser operations

The existing jobs/wizard, schedules, PBS and SQL connections, SQL discovery and
checks, notifications, metrics, encryption keys, snapshot browsing, file restore,
SQL restore and restore-to-file screens use the existing engine protocol. Live
progress and cancellation work through a bounded streamed HTTP response. Closing
the browser disconnects monitoring; it does not send cancellation. The engine's
existing run/restore disconnect semantics still apply. Check running jobs before
retrying after a network failure; requests are never automatically replayed.

**Add folder**, **Add files** and destination selection open a server-path dialog.
Enter absolute paths on the backup server (`C:\Data`) or UNC paths
(`\\fileserver\backups`), one per line. Browser-local file upload is not used. The
engine's service identity or supplied destination credentials must have access.
Paths are validated again by the existing backup/restore engine when operated on.

Appearance supports System, Light and Dark; the explicit choice persists on the
browser. Main tabs have URLs and support browser Back/Forward. Editor drafts and
credentials stay out of browser history.

`GET /health/live` checks the web host; `GET /health/ready` also pings the configured
engine socket and returns 503 if it cannot connect. These endpoints do not require
a session but do require the configured Host header. The privileged JSON API
requires an authenticated session and same-origin requests with `X-PBSGui-Client: web`.

## Build and verify

On a Windows development machine with Rust/MSVC and C++ Build Tools:

```powershell
powershell -File scripts/build-server-core.ps1 -Version development
cargo test -p pbsgui-web
node --test ui/tests/transport.test.cjs
```

The ZIP contains the engine, web host, web configuration console, complete CLI,
installation script, guides and license. Frontend assets are embedded in `pbsgui-web.exe`.
A `.sha256` file accompanies the archive. Package builds link the Microsoft C
runtime statically, so a separate Visual C++ Redistributable is not needed.
`-SkipBuild` is for CI or a build already made with
`RUSTFLAGS=-C target-feature=+crt-static`; ordinary Cargo builds may require the
Visual C++ runtime. No Tauri build or WebView2 installer is
in this package. CI validates the headless crates on Linux and Windows separately
from the optional desktop build. Existing IPC server round-trip tests on Windows
need an elevated test console because production named pipes allow only SYSTEM
and Administrators; web HTTP integration tests use a test-only pipe with the
current user's default ACL, leaving production pipe security unchanged.

For isolated development without touching machine service settings:

```powershell
pbsgui-config --config C:\Temp\pbsgui-web.json reset-key
pbsgui-web --config C:\Temp\pbsgui-web.json serve
```

Use an elevated foreground web host when connecting to the real engine's protected
pipe. Custom configuration paths are supported only for foreground operation;
service management always uses the protected machine configuration.

## HTTP to HTTPS redirect

With TLS enforcement enabled, a plain HTTP request on the configured listener
port receives an HTTPS redirect on that same port. Paths and query strings are
preserved; restricted public URLs use their configured origin. Plain HTTP cannot
reach application or sign-in handlers in TLS mode. No separate port 80 listener
or firewall rule is created. Disabling TLS restores ordinary HTTP operation.
