//! Shared IPC protocol and transport for pbsgui.
//!
//! The unprivileged GUI talks to the backup engine over a local socket (a named
//! pipe on Windows). This crate defines the message types ([`Request`],
//! [`Reply`]) and the transport ([`serve`], [`send_request`]). It depends only on
//! serde and the socket library, so the GUI does not pull in the engine's backup
//! dependencies.

pub mod protocol;
pub mod provision_helper;
pub mod transport;
pub use pbsgui_core::{accounts, console, recovery};

pub use pbsgui_core::accounts::{Role as UserRole, User as LocalUser};
pub use protocol::{
    CertificatePreview, CheckStatus, DestCredentials, EmailSecurity, EmailSettings,
    EncryptionKeyInfo, FileInfo, Job, JobDestination, JobSource, MetricsMode, MetricsSettings,
    NotificationSettings, NotifyChannel, PbsServer, PbsSetup, RelayAgentInfo, Reply, Request,
    RunningJob, Schedule, SnapshotInfo, SqlAuth, SqlAuthMode, SqlBackupType, SqlCertificatePreview,
    SqlCertificateTrust, SqlCheck, SqlConnection, SqlDatabase, SqlDiscoverySource, SqlFullPoint,
    SqlInstance, SqlProbe, SqlProtection, SqlProvisionPlan, SqlReplica, SqlRestorePoint,
    SqlRestoreWindow, SqlStaging, SqlTemporaryCredentials, SqlTopology, UpdateSchedule,
    UpdateSettings, WebhookSettings,
};
pub use transport::{
    send_request, send_request_typed, serve, serve_typed, socket_name, ErrorReply, Responder,
    DEFAULT_SOCKET,
};
