# Troubleshooting

## The CLI or web host cannot reach the engine

Run these from an elevated terminal:

```powershell
pbsgui-cli engine-service status
pbsgui-cli status
```

The Windows control pipe permits SYSTEM and Administrators. A normal non-elevated
terminal can therefore fail even when the service is running. The default pipe
is `pbsgui-engine-v11`; a foreground engine using a different socket needs a matching
CLI `--socket` or web `engine_socket` setting. Use matching binaries from one package.

`/health/live` only proves that the web host is running. `/health/ready` also pings
the engine and returns 503 if it cannot connect. Stopping/restarting the web host
does not restart the engine.

## Remote browser access fails

- New installations listen on `0.0.0.0:8079` with HTTP allowed. Existing listener
  bindings are preserved on upgrade; inspect them using `pbsgui-config show`.
- `pbsgui-config set --enforce-tls true` enables HTTPS with an automatic machine
  identity. Browser trust warnings are expected until it is trusted or replaced.
- Install a replacement separately with `certificate install --certificate FILE
  --private-key FILE`. This does not change the TLS enforcement setting.
- The installer creates a scoped firewall rule only when selected. Its default
  covers Domain/Private networks and the local subnet. Review the administration
  subnet and configured port if a workstation cannot connect.
- Host/Origin restrictions are off by default. If explicitly enabled with
  `--restrict-public-url true`, use the configured origin and matching port/scheme.
- Run `pbsgui-config test --json` for TCP, HTTP/TLS and readiness checks;
  `test --preflight` checks bind availability before startup. Local checks cannot
  prove inbound firewall reachability: use `Test-NetConnection SERVER -Port 8079`
  from another machine.

Use the exact commands in [web configuration]({{wiki}}/Windows-Server-Core).

## Access key lost, sessions expired, or repeated sign-in failures

The web key is separate from PBS tokens and backup encryption keys. Rotate only
the web access key with the console:

```powershell
pbsgui-config reset-key
pbsgui-config service restart
```

The new key is shown once. Restarting applies it and revokes sessions. Session
lifetime is configurable from 1 to 1440 minutes. Restarted services require a new
sign-in; sign-out removes the current session. After ten sign-in attempts in a
minute, wait for the rate-limit window to reset before trying again.

The web console remains usable when the listener is disabled. Show settings and
re-enable it without a browser:

```powershell
pbsgui-config show
pbsgui-config set --enabled true
pbsgui-config service restart
```

## A path or share cannot be read/restored

Paths refer to the server. For file sources, grant the engine's service identity
access. LocalSystem normally reaches domain resources as the computer account.
For a restore destination, use the optional destination username plus hidden
password input when required. A browser-local file selection is not a server path.

Review backup warnings: a skipped locked/unreadable/cloud-only file is not proof
that the complete intended source was protected. VSS and actual source permissions
need qualification on the installed server.

## SQL readiness or restore fails

```powershell
pbsgui-cli sql probe SQL-ID
pbsgui-cli sql check SQL-ID
pbsgui-cli snapshots window SQL-JOB-ID MyDatabase
```

Check TCP/IP, the login identity and sysadmin/VDI prerequisites. Point-in-time
recovery also needs the full/log chain and an appropriate recovery model. Use a
new recovery database name before testing **WITH REPLACE**. Do not assume that a
listed snapshot alone proves its full recovery chain or restored data is correct.

## Signed-store corruption or a changed service account

The engine refuses a store with an invalid signature instead of overwriting it.
Preserve the original files. Check whether the service was switched to a Windows
identity with a different credential store/signing key. Restore the intended
identity or follow a deliberate recovery procedure; do not delete the store or
regenerate backup keys as an attempted sign-in fix.

## Running operational checks

WinRM Negotiate `0x80090350` is a remote-authentication failure, not confirmation
that installation or removal ran. Use local `Manage-PBSGui.ps1` while remote
access is blocked. Optional WinRM setup does not repair client credentials/domain
trust automatically. See [maintenance and remoting]({{wiki}}/Installation-Choices#optional-winrm-setup-and-diagnostics).

```powershell
pwsh -File scripts/Test-Operational.ps1 -Profile Offline
pwsh -File scripts/Test-Operational.ps1 -Profile Package -PackagePath .\dist\pbsgui-server-core-development-windows-x64.zip
```

Read `results.json`, `junit.xml` and the failed stage log. Skipped live tests are
not a recovery success. Default tests do not install or control machine services.
On Windows, production pipe round-trip checks are skipped without elevation.

The change-detection regression fix preserves subsecond mtimes. An existing
fingerprint may therefore trigger one new backup after upgrading. Metadata-based
change detection still cannot detect edits that deliberately preserve both size
and modification time.
