//! Machine-wide outbound TLS policy, stored in the protected configuration folder.
use serde::{Deserialize, Serialize};
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub ignore_certificate_errors: bool,
}
static ENGINE_POLICY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
pub fn load() -> Settings {
    std::fs::read(crate::config::config_dir().join("tls-settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
pub fn ignored() -> bool {
    ENGINE_POLICY
        .get()
        .copied()
        .unwrap_or_else(|| load().ignore_certificate_errors)
}
/// Invoking-user helpers obtain this policy over the authenticated engine pipe.
pub fn use_engine_policy(ignore_certificate_errors: bool) {
    let _ = ENGINE_POLICY.set(ignore_certificate_errors);
}
pub fn save(ignore_certificate_errors: bool) -> anyhow::Result<()> {
    crate::signed::write_atomic(
        &crate::config::config_dir().join("tls-settings.json"),
        &serde_json::to_vec_pretty(&Settings {
            ignore_certificate_errors,
        })?,
    )
}
pub fn install_policy() {
    pbs_client::session::set_certificate_policy(ignored);
}
