# Security and vulnerability validation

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

The desktop locks a compatible Tauri runtime/build/code-generation cohort. Newer
macros generated API calls absent from the selected runtime, so these packages
must be upgraded together. Patched transitive dependencies remain in the lockfile.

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

## SQL certificate requirement

Use a SQL Server certificate whose SAN matches the configured host, issued by a
CA trusted by the backup service identity. With the default LocalSystem service,
install the intended issuing CA/intermediate certificates into the appropriate
Local Computer trust stores. A self-signed SQL login certificate is no longer
accepted automatically. SQL connectivity/readiness checks report certificate
failures. This is separate from PBS fingerprint pinning and the browser's web
listener certificate.

## Recorded scanner results

The local remediation scans on 2026-12-15 used:

| Check | Tool | Result |
| --- | --- | --- |
| Rust dependencies, full workspace | Cargo Audit 0.23.0 / current RustSec database | 0 vulnerability matches; 10 advisory warnings below |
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

## Remaining advisory warnings

These warnings remain visible in Cargo Audit's JSON output. They are not silently
ignored or represented as a fully clean dependency audit.

| Advisory | Dependency | Status |
| --- | --- | --- |
| RUSTSEC-2026-0543 | chrono 0.4.46 | Unmaintained; replacing scheduling/date APIs needs a separate migration |
| RUSTSEC-2024-0370 | proc-macro-error 1.0.4 | Unmaintained transitive build dependency |
| RUSTSEC-2025-0134 | rustls-pemfile 2.2.0 | Unmaintained PEM parser; replacement remains to be planned |
| RUSTSEC-2025-0081 | unic-char-property 0.9.0 | Unmaintained Unicode helper through the compatible desktop dependency cohort |
| RUSTSEC-2025-0075 | unic-char-range 0.9.0 | Unmaintained Unicode helper through the compatible desktop dependency cohort |
| RUSTSEC-2025-0080 | unic-common 0.9.0 | Unmaintained Unicode helper through the compatible desktop dependency cohort |
| RUSTSEC-2025-0100 | unic-ucd-ident 0.9.0 | Unmaintained Unicode helper through the compatible desktop dependency cohort |
| RUSTSEC-2025-0098 | unic-ucd-version 0.9.0 | Unmaintained Unicode helper through the compatible desktop dependency cohort |
| RUSTSEC-2024-0429 | glib 0.18.5 | Soundness warning through optional Linux GTK desktop dependencies; not in the Windows package |
| RUSTSEC-2026-0097 | rand 0.7.3 | Soundness warning through Windows `winauth`; concerns a custom logger recursively using the RNG |

The application uses tracing and does not intentionally install the recursive RNG
logger described by the rand advisory. That limits the identified trigger; it
is not a substitute for removing the old transitive dependency. A patched glib
requires upgrading the older GTK dependency chain. Follow-up migration is still
needed for these warnings.

The [security workflow run for code revision 1026905](https://github.com/cormierconsulting/pbsgui/actions/runs/49478884307)
passed all five gates. Its artifacts contain the full source observations,
all ten dependency warnings and redacted secret-scan output.

## Reproduction and boundaries

From a checkout, with the pinned scanner versions installed:

```powershell
cargo audit --file Cargo.lock --json
npm audit --prefix .github/tools --json
semgrep scan --config p/default --config p/security-audit --config p/rust --metrics=off --strict --exclude artifacts --exclude target --exclude dist --exclude .github/workflows .
zizmor --offline --format json .github/workflows
gitleaks git --redact=100 --report-format json --report-path gitleaks.json .
```

The CI source gate fails on Semgrep warning/error findings and scanner errors;
the workflow gate fails at medium or higher. Informational observations and
RustSec warning categories remain in reports. No scanner exclusion allows a
known Rust vulnerability to pass the dependency gate.

Use an administrator-owned installation folder that unprivileged users cannot
modify, normally `C:\Program Files\PBSGui`, especially when opting into machine
PATH. Keep TLS private keys and backup encryption keys protected. The scan does
not qualify arbitrary custom installation-folder ACLs, prove the absence of new
vulnerabilities, or replace live Server Core, SQL/PBS restore, VSS, reboot or
penetration testing. See [OPERATIONAL-TESTS.md](OPERATIONAL-TESTS.md).
