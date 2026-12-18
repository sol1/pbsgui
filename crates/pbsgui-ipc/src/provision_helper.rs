//! Sidecar invocation preserving the caller's Windows identity and keeping secrets off argv/disk.
use crate::{Reply, Request};
use std::{io, path::Path, process::Stdio, time::Duration};
use tokio::io::AsyncWriteExt;
pub async fn invoke(
    executable: &Path,
    socket: &str,
    token: &str,
    request: &Request,
) -> io::Result<Reply> {
    let mut command = tokio::process::Command::new(executable);
    command
        .args(["sql-provision", "--socket", socket])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command.spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("Provisioning stdin unavailable"))?;
    let bytes = serde_json::to_vec(&serde_json::json!({"session_token":token,"request":request}))?;
    if bytes.len() >= 512 * 1024 {
        return Err(io::Error::other("Provisioning request too large"));
    }
    stdin.write_all(&bytes).await?;
    stdin.shutdown().await?;
    drop(stdin);
    let output = tokio::time::timeout(Duration::from_secs(900), child.wait_with_output())
        .await
        .map_err(|_| {
            io::Error::other(
                "Provisioning helper timed out; review partial SQL results before retrying",
            )
        })??;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let line = output
        .stdout
        .split(|b| *b == b'\n')
        .rev()
        .find(|l| !l.is_empty())
        .ok_or_else(|| io::Error::other("Provisioning helper returned no reply"))?;
    serde_json::from_slice(line).map_err(io::Error::other)
}
