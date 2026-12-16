# Requested release sequence

- Core 5: expedited SQL certificate preview/explicit acceptance and pinned trust;
  full-version installer filenames. Defer test/security/package gates at the
  operator's request, then run all deferred checks for the subsequent release.
- Core 6: guided PBS setup (host/auth, preview/accept certificate, datastore and
  optional namespace selection, automatic repository formatting with Advanced
  manual entry). Add configuration Show/Copy firewall command and automatic
  configuration failure fallback. Substitute the configured listener port in
  both positions in this exact template:

  ```powershell
  New-NetFirewallRule -DisplayName 'PBSGui web {ConfiguredPort}' -Direction Inbound -Protocol TCP -LocalPort {ConfiguredPort} -Action Allow
  ```

  Identify the target server and elevated PowerShell requirement. Run all
  deferred validation before publishing Core 6.
- Core 7: local user management, mandatory master-admin creation after initial
  access-key entry, required credentials for application access, and Admin,
  Config and Read-only role enforcement in the backend.

PBSGui remains independent of Common.UI and the operator's other applications.
