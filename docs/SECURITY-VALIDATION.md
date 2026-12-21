# Security and vulnerability validation


Core 9: see [local accounts and role setup](LOCAL-ACCOUNTS.md) and
[native SQL staging, restricted credentials and agent-free Always On](SQL-CREDENTIALS.md).
Core 9 is an expedited test release; full standard verification is deferred to Core 10.

The development branch is checked with dependency advisory scanning, source static
analysis, workflow security analysis and a full-history secret scan. The GitHub
[Security scans workflow](../.github/workflows/security.yml) runs on pushes and
pull requests and can also be started manually. It uploads redacted JSON reports
as `security-reports`. Failure is visible in the workflow result.

## Scope and initial remediation

The baseline was commit `1980a22`. Cargo Audit 0.23.0 initially reported **40 known
vulnerability matches** across the complete workspace lockfile, including optional
desktop and platform-specific dependencies. Updating compatible dependencies,
upgrading `ruzstd` to 0.9.1, and replacing Tiberius's obsolete rustls backend with
native TLS removed those matches. Windows SQL connections use Schannel; Linux
builds require OpenSSL development libraries. The PBS/web/relay rustls provider
uses AWS-LC, with supported post-quantum key exchange and classical fallback.

The desktop locks a compatible Tauri runtime/build/code-generation cohort. The
workspace now requires Rust 1.92 or newer, allowing the maintained Tauri/GTK/GLib
cohort to resolve together. Both Windows and Linux desktop support remain.

The source/workflow review also changed:

- Release tag and signing data are passed as environment data rather than inserted
  into shell source. Third-party Actions are pinned to complete commit hashes.
- Checkouts do not persist GitHub credentials. CI uses read-only repository
  permissions; release builds no longer restore a potentially poisoned build cache.
- The Tauri build tool and its npm dependencies are locked in `.github/tools`.
- Windows IPC listener creation fails if its administrator-only descriptor cannot
  be constructed. Configuration directory creation/ACL failures stop startup.
- Existing configuration files receive administrator ownership and protected ACLs.
  Hardening uses object handles, rejects reparse points and blocks replacement
  while setting permissions; an isolated elevated Windows test covers this.
- The engine service reports startup/IPC failures instead of silently waiting
  after its listener has failed.
- Both online and embedded WebView2 installers must pass trusted Microsoft
  Authenticode verification before execution.
- SQL connections require encryption and certificate/host validation; the previous
  unconditional `trust_cert()` bypass was removed.
- The standalone engine port-access helper requires an explicit automatic action
  and OS administrator privileges. Command printing is read-only. Automatic setup
  uses system PowerShell and its trusted NetSecurity module, validates the numeric
  port, limits changes to a named helper-owned Domain/Private rule and refuses
  conflicting owner markers. It does not open Public profiles or alter services.

## SQL certificate requirement

The web listener policy in `cormier-core.2` is configurable independently of SQL
transport security. New web configurations use HTTP on `0.0.0.0:8079`, with TLS
enforcement and public URL/Host/Origin restrictions off. HTTP transmits the access
key and administration traffic without encryption. Administrator authentication,
request schema checks, same-site cookies and the application header for mutations
remain in place; CORS access is not granted to unrelated sites. Strict URL checks
can be enabled explicitly. Enabling TLS uses a persistent, protected self-signed
machine identity unless a replacement PEM pair has been installed separately.
Browser trust warnings are expected for that automatic identity. Configuration
diagnostics pin its certificate and verify handshake signatures; they do not
disable certificate validation globally. Web TLS policy is separate from SQL trust.

By default, use a SQL Server certificate whose SAN matches the configured host, issued by a
CA trusted by the backup service identity. With the default LocalSystem service,
install the intended issuing CA/intermediate certificates into the appropriate
Local Computer trust stores. A self-signed SQL login certificate is no longer
accepted automatically. SQL connectivity/readiness checks report certificate
failures. This is separate from PBS fingerprint pinning and the browser's web
listener certificate.

Core 5 adds explicit per-connection **Trust server certificate** acceptance. The
operator must preview and accept the server certificate; chain trust, validity
dates and hostname matching are then replaced by an exact SHA-256 pin checked
before LOGIN7. Preview itself aborts before login. Changed certificates fail
before credentials are sent. Verify the displayed fingerprint independently.
The native Tiberius callback patch is documented in `vendor/tiberius/README.pbsgui.md`.
Core 6's isolated TDS/TLS fixtures cover preview without login, accepted expired
self-signed/name-mismatched certificates, default strict trust and changed pins.

Guided PBS setup likewise requires preview and acceptance before discovery sends
API token credentials. Its TLS preview sends no HTTP request. Discovery enforces
the pin, bounds metadata responses, rejects header injection, redacts reflected
secrets and limits stored-secret reuse to the same host/port/token identity.
Only token-accessible datastores/namespaces are listed; no extra audit/admin grant
is required just for discovery. TLS signatures remain checked during preview.

## Recorded scanner results

Core 6's first scan found zero dependency vulnerabilities/advisory warnings and
zero warning/error source findings or medium/high workflow findings. The history
secret scan flagged the Cargo workspace line listing `vendor/winauth` and
`vendor/tiberius` as a generic API key. These are directory names, not credentials.
`.gitleaksignore` records only that exact historical commit/file/rule/line
fingerprint; no path, credential pattern or rule is excluded globally. The final
release must pass a fresh complete scan with that reviewed exception.

The local remediation scans on 2026-12-15 used:

| Check | Tool | Result |
| --- | --- | --- |
| Rust dependencies, full workspace | Cargo Audit 0.23.0 / current RustSec database | 0 vulnerability matches; 0 advisory warnings after remediation |
| Locked Tauri build tooling | npm audit | 0 reported vulnerabilities |
| Application source | Semgrep CE 1.189.0; `p/default`, `p/security-audit`, `p/rust` | 0 warning/error findings; 56 informational review observations |
| GitHub Actions | zizmor 1.33.1, offline audits | 0 medium/high findings; one informational suggestion to use `gh release` |
| Full Git history | Gitleaks 8.30.1, full redaction | 0 secrets detected in the scanned history |

The Semgrep source run applied 232 relevant rules to 146 targets with no parser
errors. Its 56 observations are 39 native `unsafe` review markers, 14 temporary
path markers (mostly tests/examples), and three `current_exe` markers used for
local application/service paths. These are retained as review observations,
not counted as confirmed exploits or suppressed with blanket source annotations.

The initial combined Semgrep run encountered errors parsing PowerShell embedded
in GitHub Actions YAML. Workflow files are therefore analyzed separately by
zizmor; they are explicitly excluded from the source Semgrep job. PowerShell and
NSIS service/installer behavior also received targeted source review and isolated
operational tests. Static analysis does not prove native FFI memory safety.

## Advisory warning remediation

All ten previous warnings have been removed from the resolved dependency graph.
The dependency gate now runs with `--deny warnings`; no advisory ignores were added.

| Advisory | Dependency | Status |
| --- | --- | --- |
| RUSTSEC-2026-0543 | chrono 0.4.46 | Replaced with Jiff; scheduler, backup timestamps and SQL STOPAT formatting migrated |
| RUSTSEC-2024-0370 | proc-macro-error 1.0.4 | Removed by the coordinated Tauri/GTK and file-dialog upgrades |
| RUSTSEC-2025-0134 | rustls-pemfile 2.2.0 | Removed by axum-server 0.9.2, which uses rustls-pki-types PEM parsing |
| RUSTSEC-2025-0081 | unic-char-property 0.9.0 | Removed by the Tauri/URL pattern upgrade |
| RUSTSEC-2025-0075 | unic-char-range 0.9.0 | Removed by the Tauri/URL pattern upgrade |
| RUSTSEC-2025-0080 | unic-common 0.9.0 | Removed by the Tauri/URL pattern upgrade |
| RUSTSEC-2025-0100 | unic-ucd-ident 0.9.0 | Removed by the Tauri/URL pattern upgrade |
| RUSTSEC-2025-0098 | unic-ucd-version 0.9.0 | Removed by the Tauri/URL pattern upgrade |
| RUSTSEC-2024-0429 | glib 0.18.5 | Updated to glib 0.22 through the maintained desktop cohort |
| RUSTSEC-2026-0097 | rand 0.7.3 | Windows authentication uses a documented winauth patch with rand 0.8.8 |

The [winauth patch](../vendor/winauth/README.pbsgui.md) retains integrated Windows
authentication and includes upstream source provenance and licenses. Its portable
protocol tests and Windows SSPI handshake run in CI. Scheduling regressions cover
DST gaps (including half-hour changes), repeated times and leap-year month ends.

The non-dependency scanner counts above record the earlier full scan at revision
`1026905`. Every push repeats all security gates; use the latest
[security workflow reports](https://github.com/Cormier-Solutions-LLC/pbsgui/actions/workflows/security.yml)
for the exact source revision and its informational observations.

## Reproduction and boundaries

Web-host Settings use the existing administrator session and application-header
checks. Only typed listener/TLS/session/URL fields can be changed; access-key
hashes, engine socket paths and arbitrary server certificate paths are excluded
from the API. Responses redact private keys and access-key hashes. Writes use a
revision check and serialize web mutations. Certificate uploads require active
host TLS, validate the pair before selecting protected files, and do not change
TLS enforcement. Invalid uploads and rejected port changes retain the active
interface; explicit listener restarts revoke sessions. Local configuration and
recovery remain available through `pbsgui-config`.

HTTP form IDs use `crypto.getRandomValues` when `crypto.randomUUID` is not
available. The fallback generates UUID v4 identifiers without weak randomness.
Regression tests exercise real form handlers, permission/body validation,
stale writes, port changes/conflicts, certificate replacement, session revocation
and native HTTP/HTTPS listener restarts.

Maintenance adds opt-in Windows remoting setup using Windows authentication
defaults and an app-owned removable firewall rule. Built-in WinRM firewall
enablement is restored to its previous state after Windows setup. It never
modifies TrustedHosts, enables Basic/unencrypted authentication or bypasses TLS.
Full wipe rejects broad/reparse paths, removes PBSGui credential targets under
the invoking user and SYSTEM, and reports other-user vault limitations. The
SYSTEM helper uses a protected directory and bounded scheduled task. Destructive
tests use mocks; elevated Windows CI tests the SYSTEM task transport with a
numeric fixture, without accessing credential vaults.

From a checkout, with the pinned scanner versions installed:

```powershell
cargo audit --file Cargo.lock --deny warnings --json
npm audit --prefix .github/tools --json
semgrep scan --config p/default --config p/security-audit --config p/rust --metrics=off --strict --exclude artifacts --exclude target --exclude dist --exclude .github/workflows .
zizmor --offline --format json .github/workflows
gitleaks git --redact=100 --report-format json --report-path gitleaks.json .
```

The CI source gate fails on Semgrep warning/error findings and scanner errors;
the workflow gate fails at medium or higher. Informational observations remain in
reports. RustSec warnings and vulnerabilities both fail the dependency gate.

Use an administrator-owned installation folder that unprivileged users cannot
modify, normally `C:\Program Files\PBSGui`, especially when opting into machine
PATH. Keep TLS private keys and backup encryption keys protected. The scan does
not qualify arbitrary custom installation-folder ACLs, prove the absence of new
vulnerabilities, or replace live Server Core, SQL/PBS restore, VSS, reboot or
penetration testing. See [OPERATIONAL-TESTS.md](OPERATIONAL-TESTS.md).
