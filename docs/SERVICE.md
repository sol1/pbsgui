# Install only the backup service on a SQL host

Install PBSGui management on your administration host. Install the separate
**PBSGui Backup Service** package on each SQL host that needs a local agent.
The service package contains one runtime executable, `pbsgui-engine.exe`, plus
installation/removal scripts and this guide. It installs no desktop, web host,
configuration application, backup CLI application or WebView2 runtime.

## Pair a SQL host

1. In PBSGui, open **Backup Services** as Admin. Enter a unique service name and
   the reachable controller hostname and relay port (normally `proxy:8317`).
2. Review and download the private enrollment file. Browser enrollment requires
   HTTPS. It includes this service's credential and the pinned controller TLS
   fingerprint; keep it private and delete your download after successful pairing.
3. Run the service installer elevated on the SQL host and select that file.
   Alternatively extract the service ZIP and run:

   ```powershell
   .\Install-PBSGui.ps1 -Components Service -NonInteractive -EnrollmentFile .\DB01-enrollment.json
   ```

   Optional `-ServiceStagingDirectory D:\PBSGuiSqlStaging` approves a new dedicated
   local staging folder. Upgrades preserve this root. An existing management
   installation cannot be silently converted to a service-only SQL host.
4. Refresh **Backup Services**, select the connected service and load its setup.
   Select the discovered local SQL Database Engine service identities allowed to
   write. Saving creates/protects the dedicated staging directory. It cannot
   adopt an existing unrelated directory or grant arbitrary Windows identities.
5. In **SQL Servers**, bind the saved SQL connection to this service. Configure
   database scope/restricted SQL credentials, then manage backup jobs and schedules
   from PBSGui as usual. Admin runs manual backups/restores; Config edits settings,
   connections and jobs. Read-only can view status.

The SQL host opens an outbound pinned-TLS connection to the controller. It needs
no inbound web/management listener or PBSGui-created firewall rule. The controller
needs inbound TCP 8317 from SQL hosts, access to SQL TDS, and access to PBS. Existing
firewall policies are preserved. The service holds only its own enrollment
credential in the LocalSystem credential vault; SQL/PBS credentials stay on the
controller. A protected temporary enrollment copy is removed after vault import.

This version manages setup, configuration, status and backup jobs. Restart,
upgrade and uninstall are local operations, not remote PBSGui actions. Unlinking
a registration revokes its controller access without removing remote software
or staged files. Remove connection/replica bindings before unlinking.

For local removal, use the installed uninstaller or
`Manage-PBSGui.ps1 -Operation Uninstall`. Add `-Wipe` only when you intend to
delete this application's settings and stored credentials. SQL backup staging
files, SQL databases and PBS repositories are retained.
