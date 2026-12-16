# Architecture

The fork provides three ways to control the same backup engine: a browser, a
complete CLI, and the optional original Tauri desktop client.

```mermaid
flowchart LR
  Browser[Workstation browser] -->|HTTPS and session cookie| Web[pbsgui-web service]
  Web -->|Protected local pipe| Engine[pbsgui-engine service]
  CLI[pbsgui-cli terminal] -->|Protected local pipe| Engine
  Desktop[Optional desktop client] -->|Protected local pipe| Engine
  Config[pbsgui-config console] -. listener and service settings .-> Web
  Engine --> PBS[Proxmox Backup Server]
  Engine --> SQL[SQL Server VDI / TDS]
  Engine --> VSS[Windows VSS and files]
  Engine --> Store[Signed configuration and OS credentials]
```

| Component | Responsibility |
| --- | --- |
| Engine | Backup/restore execution, scheduling, PBS protocol, SQL/VSS, connection secrets and durable job state |
| Web host | Embedded HTML/JS/CSS, session authentication, origin/authority validation and bounded streamed engine replies |
| Web configuration console | Listener, optional TLS/URL filtering, machine/replacement certificates, port diagnostics, sessions, keys and services |
| Full CLI | Guided configuration and scriptable backup/restore administration directly over IPC |
| Optional desktop client | Original Tauri shell using the same frontend and engine |

The engine and web host run as separate LocalSystem Windows services. The web
service depends on `pbsgui-engine`. Closing a browser or stopping the web host
does not send a backup cancellation. The CLI can still manage the engine when
the web host is unavailable.

Machine settings are in `%ProgramData%\pbsgui`, with SYSTEM/Administrators ACLs.
Connection secrets, backup encryption keys and the store-signing key are owned
by the engine's Windows credential identity. The web access key is separate:
`web.json` stores its SHA-256 digest, and browser sessions are held in memory.

The default local pipe is `pbsgui-engine-v11`. Changing the web listener does not
change that pipe. The full CLI can select another pipe using `--socket`.
Frontend and protocol compatibility are tested by the browser adapter suite and
real-handler cross-interface workflows.

The headless package embeds frontend assets into `pbsgui-web.exe` and statically
links the C runtime. It does not depend on a browser engine installed on Server
Core. Browser rendering happens on the administrator's workstation.

See [operational testing]({{wiki}}/Operational-Testing) for the distinction between
local component/interoperability checks and environment-dependent recovery qualification.
