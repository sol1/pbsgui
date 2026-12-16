# PBSGui Cormier Core 0.4.0-cormier-core.5 — expedited

This unsigned fork prerelease is expedited at the operator's request. Test,
security and native package validation gates are deferred to Core 6. Compilation
is required to create the installers; publication does not mean the deferred
checks passed.

- SQL connections offer **Trust server certificate**. Preview the subject,
  issuer, dates, names, SHA-256 fingerprint and PEM, then explicitly select
  **Accept this certificate** before Test or Save.
- Accepted certificates may be self-signed, expired or have a different hostname.
  TLS stays required. The actual TLS peer is pinned before SQL authentication;
  a changed certificate requires another preview and acceptance. Preview sends
  no SQL credentials. Existing connections keep normal certificate validation.
- The accepted pin applies to connection tests, database discovery, backups,
  relay SQL connections and restores. CLI connection editing offers the same
  flow; `pbsgui-cli sql certificate HOST --port 1433` previews only.
- Full-version installers:
  `pbsgui_0.4.0-cormier-core.5_x64-setup.exe` and
  `pbsgui_0.4.0-cormier-core.5_x64-setup-online.exe`.

Numeric Windows product metadata stays 0.4.0; the engine build identifies Core 5.
Guided PBS setup, configured-port firewall command generation and deferred
validation are scheduled for Core 6. Local users and required master-admin
setup are scheduled for Core 7.
