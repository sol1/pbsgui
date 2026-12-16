# PBSGui Cormier Core 0.4.0-cormier-core.11

Keep administrator firewall settings intact during upgrades, uninstall and full
wipe. This release includes all cumulative Core 10 features and narrows cleanup
to rules PBSGui can identify as its own.

- Remove display-name matching and wildcard port-rule matching from cleanup.
- Require exact PBSGui rule names and owner groups in the local PersistentStore.
- Recognize older unmarked installer rules only with their saved creation flag
  and exact `pbsgui-web.exe` application path.
- Update verified installer rules in place; refuse conflicting rules and preserve
  uncertain ownership for manual review.
- Add regression scenarios for manual PBSGui labels, shared ports, foreign owner
  groups/programs, missing/stale records, duplicate names and built-in WinRM rules.
- Preserve the exact copyable configured-port command. Manually created unmarked
  rules are intentionally left for the administrator to remove.

Full-version installer names:
`pbsgui_0.4.0-cormier-core.11_x64-setup.exe` and
`pbsgui_0.4.0-cormier-core.11_x64-setup-online.exe`.

This fork's artifacts are unsigned. Live SQL/PBS backup, restore and failover
qualification remains separate from the automated build/package checks.
