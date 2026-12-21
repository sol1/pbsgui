# PBSGui fork documentation

PBSGui backs up Windows files and SQL Server databases to Proxmox Backup Server.
This fork adds a standalone web interface, a complete terminal interface and
repeatable operational validation for headless Windows Server Core use.

**These changes are on [{{branch}}]({{repo}}/tree/{{branch}})** and the fork's
`main` branch. [Cormier Core 15]({{repo}}/releases/tag/v0.4.0-cormier-core.15)
repairs installer extraction and local administration, persists Proxmox trust
updates, and adds encrypted application configuration backup/recovery. It includes
Core 14 SQL provisioning and replica prompts.
It includes Core 13's Proxmox VE sign-in, access-group membership, role mappings
and one-use local admin recovery, Core 12's separate SQL-host backup service package,
management from PBSGui and same-port HTTP-to-HTTPS redirects, plus Core 11's
firewall ownership protection and the earlier guided PBS setup, local sign-in
roles, native SQL backup staging and minimum-credential setup tools.
Use a release package or workflow artifact that matches the source revision you
intend to test; installers include the full fork version in their filenames.

| Guide | Contents |
| --- | --- |
| [Configuration backup and recovery]({{wiki}}/Configuration-Backup) | Encrypted downloads, scheduled PBS copies, portable credentials and offline administration |
| [Installation choices]({{wiki}}/Installation-Choices) | Original Desktop, Web, CLI or All; graphical, console and unattended installation |
| [SQL-host backup services]({{wiki}}/Backup-Services) | Separate service-only installation, enrollment, configuration, status and job management |
| [Proxmox VE sign-in]({{wiki}}/Proxmox-Authentication) | Root PAM setup, access-group membership, application roles and single-use local admin recovery |
| [Security validation]({{wiki}}/Security-Validation) | Source, dependency, workflow and secret scans; remediation of all ten advisory warnings |
| [Getting started]({{wiki}}/Getting-Started) | Downloads, prerequisites, full or CLI-only installation, first backup and upgrades |
| [Windows Server Core and web configuration]({{wiki}}/Windows-Server-Core) | Listener, HTTPS certificates, access keys, sessions, firewall and web service commands |
| [Complete CLI reference]({{wiki}}/CLI-Reference) | Guided menus, scripting, JSON, jobs, connections, restores and secret handling |
| [Backup and restore workflows]({{wiki}}/Backup-and-Restore) | Practical file/SQL workflows and encryption key handling |
| [Architecture]({{wiki}}/Architecture) | How the engine, web host, consoles, stores and optional desktop client fit together |
| [Operational testing]({{wiki}}/Operational-Testing) | Offline/package validation, live recovery profiles and JSON/JUnit evidence |
| [Manual integration checklist]({{wiki}}/Manual-Integration-Checklist) | VSS, SQL point-in-time, Always On, scheduling and real notification qualification |
| [Troubleshooting]({{wiki}}/Troubleshooting) | Engine access, sign-in, HTTPS, paths, credentials and recovery failures |
| [Change history]({{wiki}}/Change-History) | Implemented development changes and validation boundaries |

Start with **Getting started**, then use either a workstation browser or an
elevated terminal on the backup server. Both interfaces share the same jobs and
connections. The web listener is optional; scheduled backups and CLI management
are owned by the engine service.

The automated local and native package checks have passed. Live PBS/SQL recovery,
VSS, service reboot behavior and Always On qualification must still be performed
against the intended environment before production use. The test guide makes
those boundaries explicit.

- [Automatic application updates](Automatic-Updates): GitHub checks, downloads and installation schedules.
