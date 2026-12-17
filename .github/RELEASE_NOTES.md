# PBSGui Cormier Core 0.4.0-cormier-core.14

SQL credential setup now prompts to add a discovered Always On replica and trust
its displayed certificate. The prompt shows the server, port, subject, issuer,
validity dates and SHA-256 fingerprint. Accepting adds the endpoint to the same
connection, pins that exact certificate and reruns preview automatically.
Declining keeps credential creation blocked until the replica is reviewed.

Corrects the server-permission check that could report a temporary provisioning
administrator, including sa, as lacking permission and leave Create required
credentials disabled. The same correction applies to readiness and native
metadata access. Routine backups retain the restricted credential model.

Credential setup explains blockers beside the creation button, including existing
login names, missing provisioning permissions, Windows-only authentication and
replicas awaiting approval. A successful preview still requires explicit review
confirmation. Editing the setup invalidates earlier approvals.

Includes Core 13 Proxmox VE sign-in, access-group roles and single-use local admin
recovery, Core 12 service-only packages and same-port HTTP-to-HTTPS redirects,
and Core 11 firewall ownership protection. Installer names include the full
0.4.0-cormier-core.14 version. Fork artifacts are unsigned. Automated fixtures
cover provisioning UI, certificate approval, declined/failed previews and stale
responses; live SQL/PBS provisioning and backup qualification remains separate.
