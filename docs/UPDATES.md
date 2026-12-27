# Checking for updates

In the desktop application, choose **Check for updates**, select a **Release
channel**, then choose **Check now**. Original (`sol1/pbsgui`) is the default.
CS (`Cormier-Solutions-LLC/pbsgui`) is an explicit alternative. Enable **Include
prereleases** to include release candidates; CS builds normally use prerelease
tags. The prerelease checkbox remains a per-dialog choice.

**Check now** previews the current selection without saving it. **Save channel**
remembers the source for future openings and checks. Closing without saving
restores the previously saved source on the next opening. Opening the dialog
reads only local preferences; GitHub is contacted only by **Check now**.

The result shows the installed engine version and a release-page link. Within
one tag family it offers only a newer semantic version. Selecting a different
family can show an equal-numbered or older release, labeled **Channel change
available** with manual installation guidance. A source change does not imply a
safe in-place downgrade or migration: follow the target release's setup and
configuration compatibility instructions before installing manually.

Checks do not download installers, stop jobs or install anything. Keep the
desktop and engine from the same release; older engines do not understand source
preferences. Installer choices, release naming and publishing behavior are
unchanged by this feature.

## Saved source and compatibility

The engine stores only the source in `update-check.json` within its existing
protected configuration directory. Missing preferences default to Original,
regardless of which build is running. Existing explicit CS selections stay CS.
No file is written just by loading preferences or checking for releases.

The dedicated preferences file accepts a legacy `repository` field for the two
known repositories, including the former `cormierconsulting/pbsgui` CS identity.
A successful explicit save writes the canonical channel. Unsupported sources,
conflicting fields, malformed settings and files over 4 KiB are reported and
preserved; saving cannot silently reset them. With the service stopped, an
administrator can inspect and repair that file, or move it aside to reset the
choice to Original. This does not import or modify the fork's full updater
settings, credentials or download cache.

## Version and network behavior

Version comparison uses the engine build's semantic version, including prerelease
identifiers. Development builds fall back to their package version and do not
identify a published installation. Build metadata does not change precedence.
Tag-family inference recognizes CS `cs` prerelease tokens and older `cormier-core`
tokens; other semantic versions are Original. This convention distinguishes a
source switch from an upgrade; it is not proof of an installed binary's provenance.

The engine requests the latest 100 releases from the selected allowlisted GitHub
repository. Original excludes CS-tagged releases; CS excludes Original tags. It
chooses the highest matching version rather than assuming API order is version
order. Drafts and malformed tags are ignored. With prereleases disabled, both
the GitHub prerelease flag and prerelease version tags are excluded. Results are
bounded to that response, not all release history.

The service identity needs outbound HTTPS access to `api.github.com`. No GitHub
token or backup credentials are sent. Anonymous API limits, network errors and
invalid responses are reported in the dialog. The five-second connection and
fifteen-second overall timeouts, redirect rejection, 2 MiB response limit and
twenty-second desktop IPC timeout remain in place.

Release links are built from validated version tags under the selected repository
and rechecked before opening the system browser. Remote descriptions and
arbitrary URLs are not rendered. There are no installer assets, downloads,
installation, source fallback or automatic update policies in this change.

## Proxies and firewalls

There is no proxy setting. The service makes the request itself, so it needs
direct outbound HTTPS from the server to `api.github.com` and nothing else; the
release page opens in the operator's own browser. Windows proxy settings are not
used. Behind a proxy the check fails with "could not contact GitHub"; in that
case check the [releases page](https://github.com/sol1/pbsgui/releases) by hand
and install the newer release as described in
[DEPLOYMENT.md](DEPLOYMENT.md#upgrades).

## Developer checks

```text
cargo test --locked -p pbsgui-engine updates::
cargo test --locked -p pbsgui-ipc
cargo test --locked -p pbsgui --lib update_tests
node --test ui/tests/updates.test.cjs
```

The Node tests use built-in modules with Node 22 and require no npm packages.
Backend HTTP tests use loopback fixtures rather than GitHub. On Windows, the IPC
socket integration tests require an elevated terminal, matching the existing
SYSTEM/Administrators-only named pipe permissions. The dialog fixtures do not
replace a native desktop smoke test of focus, Escape/Close and browser handoff.
