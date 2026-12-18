# SQL-host backup services and controller connections

PBSGui can manage SQL hosts from a separate administration machine. Install the
normal web/desktop/CLI management package on that machine and the independent
**PBSGui Backup Service** package on SQL hosts that need an agent. See
[SERVICE.md](SERVICE.md) for guided enrollment and configuration.

The SQL-host service opens an outbound pinned-TLS connection to the controller
(normally TCP 8317). It exposes no inbound web or application IPC listener, runs
no local scheduler, and stores no SQL/PBS credentials. The controller keeps the
saved SQL/PBS connections, credentials, schedules, snapshot catalog and roles.

Routine SQL backups use native BACKUP DATABASE / BACKUP LOG to a protected local
staging folder on the selected SQL host, then stream the completed file to the
controller. The controller performs chunking, deduplication, compression,
encryption and PBS upload. SQL Server's own disk backup must run on its eligible
replica; the controller sends the TDS commands with the scoped backup login.
No routine sysadmin server role is needed. Limited metadata procedures use a
certificate principal; their server permissions are not granted to the backup
login. See [SQL-CREDENTIALS.md](SQL-CREDENTIALS.md).

VDI remains for direct restores using separate temporary elevated credentials.
Normal backups do not fall back to privileged VDI. Native backup files can also
be exported for separately authorized/manual SQL restores.

| Connection | Direction | Typical port |
| --- | --- | --- |
| SQL-host service to controller | Outbound from SQL host | TCP 8317 |
| Controller to SQL instance | Outbound from controller | SQL instance's TDS port, often TCP 1433 |
| Controller to PBS | Outbound from controller | TCP 8007 |
| Browser to management web host | Inbound on controller | Configured web port, initially TCP 8079 |

Limit controller relay access to your SQL hosts using your normal Windows
firewall policy. The service-only installer does not open an inbound port or
change other firewall settings. Existing legacy relay agents remain visible;
install the service-only package and enroll them to enable the new configuration
page. Setup/configuration/status and backup jobs are managed in PBSGui. Service
restart, upgrade and uninstall are performed locally in this version.

Agent-free SQL Server 2019 Always On remains supported. Keep one logical DB01
profile with reviewed replica endpoints and restricted UNC staging. Adding a
service is optional and does not require a separate DB02 saved connection or a
DB02 installation. Existing UNC staging and per-replica routing are preserved.

Legacy `pbsgui-engine relay add-agent/join/show/staging` tools remain available
for existing deployments. New installs should use guided enrollment, which
imports each machine credential under the Windows service's own identity.
