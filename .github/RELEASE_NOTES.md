# PBSGui Cormier Core 0.4.0-cormier-core.12

Install only the backup service on SQL hosts, and manage it from PBSGui on your
administration host. This release includes the Core 11 firewall ownership fix.

- Add a separate service-only installer and ZIP, plus a Service selection in the
  combined installer. SQL hosts install no web/desktop/config/backup CLI app or
  WebView2 runtime.
- Add Backup Services enrollment, status, approved staging configuration and a
  saved-service selector for SQL connections, with corresponding CLI commands.
- Keep per-service credentials in the service's own Windows vault, use pinned
  outbound TLS, and leave SQL/PBS credentials and schedules on the controller.
- Permit Config to manage settings and jobs, Admin to enroll/unlink and run
  backup/restore operations, and Read-only to inspect service status.
- Restrict remote staging configuration to locally approved dedicated roots and
  discovered SQL service accounts. Existing/unrelated directories and reparse
  points are rejected. Staged backup files are preserved by local uninstall.
- Redirect plain HTTP to HTTPS on the same web port when TLS is enabled, while
  preserving ordinary HTTP when TLS is disabled. No extra listener/firewall rule.
- Keep agent-free SQL Server 2019 Always On and existing UNC/per-replica settings.

Remote restart, upgrade and uninstall are not part of this service-management
version. Local installer/uninstaller and console maintenance remain available.

All installer names include the full fork version. The new SQL-host installer is
`pbsgui-service_0.4.0-cormier-core.12_x64-setup.exe`; management installers are
`pbsgui_0.4.0-cormier-core.12_x64-setup.exe` and the `-setup-online.exe` variant.
This fork's artifacts are unsigned. Live SQL/PBS recovery/failover qualification
requires designated disposable targets and is separate from automated checks.
