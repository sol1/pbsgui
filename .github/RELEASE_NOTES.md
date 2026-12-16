# PBSGui Cormier Core 0.4.0-cormier-core.2

This fork prerelease adds configurable web transport, automatic machine certificates and network diagnostics to the original desktop, web and full CLI interfaces.

## Changes in cormier-core.2

- TLS enforcement is an on/off setting in pbsgui-config and defaults off. New installations listen on all IPv4 interfaces at port 8079, using HTTP.
- Host and Origin restrictions are off by default. The public URL is an optional hint; IP addresses, aliases and other origins work without URL setup. Administrator sign-in remains required.
- Enabling TLS automatically creates and reuses a self-signed machine identity in the protected configuration directory. A CA-issued or hostname-matching certificate is not required to start HTTPS. Browsers can show trust warnings until that identity is trusted or replaced.
- Certificate installation is a separate command/menu step. Replacement PEM pairs are validated, copied into protected storage and selected without changing TLS enforcement.
- Existing HTTPS configurations retain HTTPS on upgrade. Existing listener addresses are preserved.
- New configuration tests check port availability, TCP reachability, PBSGui HTTP/TLS health, certificate/key matching, the selected certificate pin and engine readiness.
- Automated regressions exercise HTTP/TLS switching, machine identity persistence, replacement certificates, rejected mismatched keys/pins, closed/occupied/non-PBSGui ports, URL filtering and authentication.
- Release ZIPs are tested before publication. Firewall setup derives its port from the listener, independently of the optional public URL.

## Quick configuration

Run in an elevated PowerShell console from C:\Program Files\PBSGui:

```powershell
.\pbsgui-config.exe set --listen 0.0.0.0:8079 --enforce-tls false --restrict-public-url false
.\pbsgui-config.exe service restart
.\pbsgui-config.exe test --json

# Optional HTTPS, using the automatic machine certificate:
.\pbsgui-config.exe set --enforce-tls true
.\pbsgui-config.exe service restart

# Optional replacement certificate, installed separately:
.\pbsgui-config.exe certificate install --certificate C:\Certificates\server.pem --private-key C:\Certificates\server-key.pem
.\pbsgui-config.exe service restart
```

The installer offers Desktop, Web, CLI or All; PATH and scoped firewall setup are optional. Use the Server Core ZIP for headless hosts or the unified ZIP/EXE installers for selectable desktop installation. The offline EXE bundles WebView2; Web/CLI selections skip its installation. ZIP checksum files are attached beside their archives.

## Release status and boundaries

This is an unsigned fork prerelease for non-production validation. HTTP sends administration credentials and traffic without transport encryption. TLS enforcement can be enabled at any time; private keys are protected by the machine configuration ACL. CORS permissions are not opened to unrelated sites, and mutations still require the application client header. SQL certificate validation and PBS fingerprint checks are unchanged.

A local port check does not prove inbound firewall/routing access. From another Windows machine, run Test-NetConnection SERVER -Port 8079. Live PBS/SQL/VSS recovery and a real Server Core deployment still require lab qualification. Source builds require Rust 1.92 or newer. Windows numeric product/file metadata is 0.4.0; the full build identifier is 0.4.0-cormier-core.2.

[Server Core configuration](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.2/docs/SERVER-CORE.md) | [Installation](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.2/docs/INSTALLATION.md) | [CLI](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.2/docs/CLI.md) | [Security validation](https://github.com/cormierconsulting/pbsgui/blob/v0.4.0-cormier-core.2/docs/SECURITY-VALIDATION.md)