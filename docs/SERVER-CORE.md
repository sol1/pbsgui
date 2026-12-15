# Web interface on Windows Server Core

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
initial listener is `http://127.0.0.1:8079`, accessible only on the server.
Configure HTTPS and a remote listener for administration from a workstation.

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

## Console management

```powershell
& 'C:\Program Files\PBSGui\pbsgui-config.exe'
```

The menu shows settings; edits listen IP/port, browser URL, PEM certificate/key,
session timeout and engine socket; rotates the access key; enables/disables the
web interface; and installs, starts, stops, restarts, inspects or removes its service.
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
.\pbsgui-config.exe reset-key
.\pbsgui-config.exe set --listen 0.0.0.0:8079 --public-url https://backup.example.internal:8079 --certificate C:\Certificates\backup.pem --private-key C:\Certificates\backup-key.pem --session-minutes 30
.\pbsgui-config.exe service restart
.\pbsgui-config.exe show
.\pbsgui-config.exe service status
```

The browser URL must match the certificate's hostname, include the listener's port,
and have no path or trailing slash. Remote listeners require HTTPS. Configure DNS
to point that hostname at this server, and use a certificate trusted by the client.
Only that exact Host and Origin are accepted. No reverse proxy or forwarded-header
trust is configured. The installer can create a scoped firewall rule when you
approve its firewall question. Otherwise, add a Windows Firewall rule restricted
to your administration subnet, for example:

```powershell
New-NetFirewallRule -DisplayName 'PBSGui web management' -Direction Inbound -Protocol TCP -LocalPort 8079 -RemoteAddress 192.168.10.0/24 -Profile Domain,Private -Action Allow
```

Open `https://backup.example.internal:8079` from the workstation and sign in with
the generated access key. Browser sessions use HttpOnly, SameSite=Strict cookies
(Secure under HTTPS), expire after the configured interval, and are lost on restart.
Sign-in is limited to ten attempts per minute across the host. The access key grants
full backup administrator access, including restores and encryption key export;
there are no individual user accounts or per-user roles in this fork.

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
