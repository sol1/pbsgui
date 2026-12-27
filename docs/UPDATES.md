# Checking for updates

In the desktop application, choose **Check for updates**, then **Check now**.
The result shows the installed engine version and, if found, a newer release
with a link to its page on `sol1/pbsgui`. Enable **Include prereleases** to include
release candidates. Stable releases are the default; the choice is not saved.

Checks run only when requested. They do not download installers, change settings,
stop jobs or install anything. Follow the release's setup/upgrade instructions
when installing manually. Keep the desktop and engine from the same release:
older engines do not understand the new check request.

## Version and network behavior

The comparison uses the engine build's semantic version, including prerelease
identifiers. This can differ from the desktop build shown in the top bar. A
development build falls back to its package version; it does not identify a
published installation. Equal precedence, including differing build metadata,
does not count as an upgrade. An older remote version is never offered.

The engine requests the latest 100 releases from the public GitHub releases API.
It chooses the highest newer semantic version in that response rather than
assuming API order is version order. Drafts and non-version tags are ignored.
With prereleases disabled, both GitHub's prerelease flag and semantic prerelease
tags are excluded. This is a bounded check, not a search of all release history.

The engine service identity needs outbound HTTPS access to `api.github.com`.
No GitHub token or backup credentials are sent. Anonymous API rate limits,
network errors and invalid responses are reported in the dialog. Requests have
a five-second connection timeout and a fifteen-second overall timeout, reject
redirects and reject response bodies over 2 MiB. The desktop also bounds its IPC
wait to twenty seconds. Retry later after a transient or rate-limit error.

Release links are constructed under `https://github.com/sol1/pbsgui/releases/tag/`
from validated version tags. Remote release descriptions and arbitrary URLs are
not rendered. This first step has no release-channel selection, installer assets,
installation or automatic update policy.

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
cargo test --locked -p pbsgui-engine updates::tests
cargo test --locked -p pbsgui-ipc
cargo test --locked -p pbsgui --lib update_tests
node --test ui/tests/updates.test.cjs
```

The Node tests use built-in modules with Node 22 and require no npm packages.
Backend HTTP tests use loopback fixtures rather than GitHub. On Windows, the IPC
socket integration tests require an elevated terminal, matching the existing
SYSTEM/Administrators-only named pipe permissions. The dialog fixtures do not
replace a native desktop smoke test of focus, Escape/Close and browser handoff.
