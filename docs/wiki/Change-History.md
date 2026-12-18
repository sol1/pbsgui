# Development change history

These changes are available on [{{branch}}]({{repo}}/tree/{{branch}}).
This page describes implementation and test evidence, not a production deployment.

Core 15 fixes nested SQL resource extraction in graphical installers and adds a
native extraction regression. Saved local Admin passwords work after joining
Proxmox, with offline console verification, input-mode repair and an elevated
local-admin reset command. Proxmox certificate rotation persists the accepted pin
without recreating reader credentials or role mappings. Password-encrypted
configuration recovery files support download, scheduled PBS copies and staged
restore of settings, credentials, certificate identities and backup encryption keys.

Core 14 corrects server-level permission checks in SQL credential provisioning,
readiness and native metadata access. Discovered Always On replicas prompt to add
the endpoint and pin its displayed certificate; accepting reruns preview. Blocked
creation shows actionable reasons beside the button. Automated fixtures cover
acceptance, rejection, certificate failures and changes during preview. Live SQL
provisioning and backup remain environment qualification work.

Core 13 adds Proxmox VE realm sign-in across web, desktop and CLI. Root PAM setup
pins the server certificate and creates PBS-SQL-Backup plus a scoped group reader;
root passwords are not saved. Members default to Read-only, with explicit Config
and Admin mappings. Protected requests revalidate tickets and membership. Web
OpenID uses a bound callback flow; TOTP/recovery challenges remain enforced.
Desktop/CLI OpenID and browser-bound security-key users can use a fully completed
Proxmox ticket. Local admin recovery uses only a CLI-generated, ten-minute,
single-use token; rotation revokes earlier recovery sessions. Automated fixtures
cover pinned TLS, MFA, group removal, OpenID state and concurrent token consumption.
Live Proxmox realms and MFA still require environment qualification.

Core 12 adds a separate SQL-host service installer/ZIP and a Backup Services
management page. Agents connect outbound with pinned TLS and per-device
credentials, without a local UI, application IPC listener or scheduler.
Setup/configuration/status and backup jobs are managed from PBSGui, with matching
CLI commands. Remote restart/upgrade/uninstall are outside this version's scope.
TLS-enabled web ports redirect plain HTTP to HTTPS on that same port.

Core 11 restricts firewall cleanup to explicitly owned local rules. Display names
and shared ports are never enough to select a rule. Older installer rules require
the recorded creation flag and exact application path. Upgrade refuses foreign
rules and updates its own rule in place. Normal uninstall and full wipe preserve
manual, unrelated and built-in Windows rules; regression fixtures cover both.

Core 6 adds guided PBS setup in web, desktop and CLI: separate host/token fields,
credential-free certificate preview and explicit acceptance, accessible datastore/
namespace discovery and test-before-save. Advanced repository entry is retained.
Console and browser Settings show deployment version/commit, generate the exact
saved-port firewall command and retain it when automatic setup fails. Normal
release validation is restored, including deferred Core 5 checks. Isolated SQL
TDS/TLS tests verify pin decisions before LOGIN7; PBS TLS fixtures verify preview
without credentials, discovery, secret redaction and IPv6 handling.

Core 5 was explicitly expedited with test/security gates deferred. It added SQL
certificate preview and accepted per-connection pins, and full fork-version
installer filenames. Its two published ZIPs subsequently passed native package
lifecycle checks; Core 6 runs the broader deferred regression/security gates.

Core 7 is queued for mandatory local accounts across all three interfaces:
Admin, Config and Read-only, with master-admin creation after access-key entry.
Config edits settings/connections/jobs; Admin also runs backups/restores and
manages users. These accounts are not included in Core 6. The separately queued
[Core 9 specification]({{repo}}/blob/{{branch}}/docs/plans/CORE9-MINIMUM-SQL-BACKUP-CREDENTIALS.md)
requires real restricted SQL/PBS backup/restore qualification before release.

Core 4 adds standalone web-host Settings for listener/TLS/session/URL changes,
separate certificate management, explicit listener restart and diagnostics. It
also fixes SQL/PBS/job forms on HTTP origins that do not expose randomUUID.
See [browser settings]({{wiki}}/Windows-Server-Core#browser-settings).

The installer maintenance update adds local inventory, uninstall/full wipe and
optional WinRM setup/checks. Uninstall removes application firewall exposure,
with ownership checks (Core 11 preserves manual rules). Full wipe handles app state and SYSTEM/current
account credentials, with explicit other-account limitations. See
[installation and maintenance]({{wiki}}/Installation-Choices#local-maintenance-and-full-wipe).

The development installer now offers Original Desktop, Web, CLI or All three,
with the shared engine included in each choice. The graphical and console
installers share component and upgrade logic. See
[installation choices]({{wiki}}/Installation-Choices) for setup and unattended flags.
Optional questions cover the system PATH and a Windows Firewall rule for the
configured web port. Both default to leaving the machine unchanged.

| Commit | Change |
| --- | --- |
| [12b2774]({{repo}}/commit/12b2774) | Standalone web UI, authenticated sessions, HTTPS configuration console, web Windows service and headless package |
| [9f82f06]({{repo}}/commit/9f82f06) | HTTP/2 authority validation for HTTPS browser access, including rejection of conflicting Host headers |
| [b6be053]({{repo}}/commit/b6be053) | Complete interactive/scriptable CLI, JSON output, streamed progress, secret handling and CLI-only installation |
| [33349e4]({{repo}}/commit/33349e4) | Operational runner, real-handler interoperability tests, native package tests, isolated test state, live recovery profiles and precise file change detection |

## Operational evidence

At commit `33349e4`, the local offline profile passed eight stages with no failures.
Two checks were explicitly skipped: production pipe ACL round trips in the
non-elevated shell, and live environment qualification. The native Windows package
profile also passed, including HTTP/2/TLS authentication and restart behavior.
The [matching GitHub Actions run]({{repo}}/actions/runs/49468953115) passed on both
Windows and Linux and produced the Windows package and operational reports.

Those reports do not claim a real Server Core installation, live PBS/SQL recovery,
VSS, Always On failover, service reboot behavior or actual notification delivery
was qualified. Use the [test catalog]({{wiki}}/Operational-Testing) and
[manual checklist]({{wiki}}/Manual-Integration-Checklist) for that evidence.

The new rapid-edit regression test demonstrated that the previous fingerprint
rounded mtimes to seconds and missed same-size edits within one second. The fix
retains filesystem timestamp precision, with the regression now passing.

## Publication and builds

The wiki is separate from the source repository. Core 3 includes the merged
firewall and maintenance changes on main; use its release package or an artifact
that matches the selected source revision.
Use [successful development workflow runs]({{repo}}/actions/workflows/headless.yml)
for the matching Server Core artifact, and inspect the operational report artifacts.

The wiki's maintained templates and publisher are in
[`docs/wiki`]({{repo}}/tree/{{branch}}/docs/wiki) and
[`scripts/Publish-Wiki.ps1`]({{repo}}/blob/{{branch}}/scripts/Publish-Wiki.ps1).
The publisher copies the full Server Core, CLI, operational testing and manual
qualification guides from their maintained source documents and rewrites wiki links.

To preview or publish subsequent documentation updates from a source checkout,
use PowerShell 7+ and authenticated Git access:

```powershell
pwsh -File scripts/Publish-Wiki.ps1 -GenerateOnly -WikiDirectory artifacts/wiki-preview
pwsh -File scripts/Publish-Wiki.ps1
```

The publisher clones the fork's separate wiki repository, updates the managed
pages, commits and pushes them. It preserves unrelated pages. For a brand-new
GitHub wiki, create its first Home page in the signed-in GitHub website before
publishing. Edit maintained source documents/templates rather than generated
wiki pages, so a later publication retains the changes.

## Core 9 cumulative test release

Includes mandatory local accounts and backend roles, restricted native SQL backup setup,
one-connection agent-free Always On, protected staging, durable upload recovery and
separate restore credentials. Core 6 guided PBS/firewall/version features are retained.
Validation is deferred by operator request to Core 10. See [SQL setup](SQL-Credentials)
and [account setup](Local-Accounts). No live SQL/PBS qualification is claimed.

## Core 10 verification follow-up

Restore standard release gates; qualify account and staging regressions,
real engine/web/CLI interoperability and native Windows packages. Fix Windows
CLI debug stack exhaustion, installer preflight and known restore-chain gaps.
Live SQL/PBS qualification remains a separate explicitly targeted operation.
