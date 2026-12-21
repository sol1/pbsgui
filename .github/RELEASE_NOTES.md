# PBSGui Cormier Core 0.4.0-cormier-core.19.1

Rebuild of Core 19 with the same application functionality. Core 19's empty
published release became immutable before assets could be attached. This version
uploads all files to a draft before publication, retains recovery artifacts and
uses the existing Windows dependency cache. No Core 19 tag or release was moved
or replaced.

Adds automatic application updates from Cormier-Solutions-LLC/pbsgui GitHub
releases. The repository remote, service download links and maintenance links
also use the new organization.

Settings > Application updates provides automatic checks, release channels,
automatic downloads, automatic installation and manual check/download/install.
Checks default to every six hours, including Cormier prereleases; automatic
download and installation remain off until configured.

Installation schedules support every day, selected weekdays, a numbered day of
the month, and first/second/third/fourth/last weekday of the month. Times use the
server's local timezone. The installation window defaults to two hours, with
busy work deferred within that window and one installation per occurrence.

Windows downloads require the completed release ZIP and checksum. Verify SHA-256
against the release checksum and GitHub asset digest before staging; reverify
before execution. A separate hidden helper validates archive paths, preserves
the installed component combination and previous program files, restarts services,
and attempts program-file rollback on failure. Active operations, pending SQL
uploads, open desktop/console windows and SQL provisioning helpers defer install.

The CLI adds updates status/check/download/install/configure. Update settings
are included in configuration backups, while package caches and transient state
are excluded. Normal configuration restoration disables automatic installation
unless schedules are explicitly resumed.

Includes Core 18 global TLS certificate policy and existing-account SQL helper
repair, Core 17 SQL password-complexity repair, and Core 15 console/local-admin
recovery, installer extraction fixes and configuration backup/recovery.

Windows service stop/replacement/restart was not performed on a live installation
as part of development. Fork artifacts remain unsigned.