use anyhow::{bail, Context};
use pbsgui_ipc::{Reply, Request};
use std::{
    io::{self, Write},
    time::Duration,
};

#[derive(Clone)]
pub struct Client {
    pub token: Option<String>,
    pub socket: String,
    pub json: bool,
    pub reveal: bool,
    pub timeout: Option<u64>,
}

/// Strip terminal control sequences from server-controlled human-readable text.
pub fn safe(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).collect()
}

pub fn output(reply: &Reply, json: bool, reveal: bool, writer: &mut impl Write) -> io::Result<()> {
    let mut value = serde_json::to_value(reply)?;
    if matches!(reply, Reply::AuthSession { .. }) {
        value["token"] = "<redacted>".into();
    }
    if !reveal
        && matches!(reply, Reply::BackupServiceManagement { .. })
        && value["view"]["enrollment"].is_object()
    {
        value["view"]["enrollment"]["token"] = "<redacted>".into();
    }
    if !reveal && matches!(reply, Reply::EncryptionKey { info: Some(info) } if !info.key.is_empty())
    {
        value["info"]["key"] = "<redacted>".into();
    }
    if json {
        writeln!(writer, "{}", serde_json::to_string(&value)?)?;
    } else {
        match reply {
            Reply::Pong => writeln!(writer, "Backup engine connected")?,
            Reply::Saved { id } => writeln!(writer, "Saved {}", safe(id))?,
            Reply::Deleted => writeln!(writer, "Deleted")?,
            Reply::Accepted { job_id } => writeln!(writer, "Started {}", safe(job_id))?,
            Reply::Progress { fraction, message } => {
                writeln!(writer, "{:>3.0}% {}", fraction * 100.0, safe(message))?
            }
            Reply::Log { line } => writeln!(writer, "{}", safe(line))?,
            Reply::Finished { success, message } => writeln!(
                writer,
                "{}: {}",
                if *success { "OK" } else { "FAILED" },
                safe(message)
            )?,
            Reply::Error { message } => writeln!(writer, "FAILED: {}", safe(message))?,
            Reply::Jobs { jobs } => {
                writeln!(writer, "ID  |  NAME  |  LAST RESULT")?;
                for job in jobs {
                    writeln!(
                        writer,
                        "{}  |  {}  |  {}",
                        safe(&job.id),
                        safe(&job.name),
                        safe(job.last_status.as_deref().unwrap_or("not run"))
                    )?;
                }
                if jobs.is_empty() {
                    writeln!(writer, "No jobs configured")?;
                }
            }
            Reply::Running { jobs } => {
                for job in jobs {
                    writeln!(
                        writer,
                        "{}  {:>3.0}%  {}",
                        safe(&job.job_id),
                        job.fraction * 100.0,
                        safe(&job.message)
                    )?;
                }
                if jobs.is_empty() {
                    writeln!(writer, "No jobs running")?;
                }
            }
            _ => writeln!(writer, "{}", serde_json::to_string_pretty(&value)?)?,
        }
    }
    writer.flush()
}

impl Client {
    pub fn display(&self, reply: &Reply) -> anyhow::Result<()> {
        output(reply, self.json, self.reveal, &mut io::stdout().lock())?;
        Ok(())
    }

    pub async fn execute(&self, request: Request) -> anyhow::Result<Reply> {
        self.exchange(request, true).await
    }

    pub async fn query(&self, request: Request) -> anyhow::Result<Reply> {
        self.exchange(request, false).await
    }

    async fn exchange(&self, request: Request, emit: bool) -> anyhow::Result<Reply> {
        if matches!(
            &request,
            Request::SqlProvisionPreview { .. } | Request::SqlProvisionApply { .. }
        ) {
            let executable = std::env::current_exe()?
                .parent()
                .context("CLI has no parent")?
                .join(if cfg!(windows) {
                    "pbsgui-engine.exe"
                } else {
                    "pbsgui-engine"
                });
            let reply = pbsgui_ipc::provision_helper::invoke(
                &executable,
                &self.socket,
                self.token
                    .as_deref()
                    .context("Application sign-in required")?,
                &request,
            )
            .await?;
            if emit {
                self.display(&reply)?;
            }
            if let Reply::Error { message } = reply {
                bail!("{}", safe(&message));
            }
            return Ok(reply);
        }
        let streaming = matches!(
            request,
            Request::RunJob { .. }
                | Request::DownloadUpdate
                | Request::Restore { .. }
                | Request::RestoreSql { .. }
                | Request::RestoreSqlToFile { .. }
        );
        let timeout =
            Duration::from_secs(self.timeout.unwrap_or(if streaming { 86400 } else { 30 }));
        let name = pbsgui_ipc::socket_name(&self.socket)?;
        let request = match (&self.token, request) {
            (
                _,
                request @ (Request::AuthStatus
                | Request::AuthProvider
                | Request::AuthOpenIdStart { .. }
                | Request::AuthOpenIdFinish { .. }
                | Request::AuthProxmox { .. }
                | Request::AuthUnlock { .. }
                | Request::AuthLogin { .. }
                | Request::AuthBootstrap { .. }),
            ) => request,
            (Some(token), request) => Request::Authenticated {
                token: token.clone(),
                request: Box::new(request),
            },
            (None, request) => request,
        };
        let mut terminal = None;
        let mut write_error = None;
        let operation = pbsgui_ipc::transport::send_request_async(name, &request, |reply| {
            if emit && write_error.is_none() {
                if let Err(error) = self.display(&reply) {
                    write_error = Some(error);
                }
            }
            if reply.is_terminal() {
                terminal = Some(reply);
            }
            std::future::ready(write_error.is_none())
        });
        tokio::select! {
            result = tokio::time::timeout(timeout, operation) => {
                result.context("engine request timed out; check running jobs before retrying")?
                    .context("cannot communicate with backup engine; is the service running and the console elevated?")?;
            }
            _ = interrupted() => bail!("disconnected from engine; running backups are not automatically cancelled"),
        }
        if let Some(error) = write_error {
            return Err(error);
        }
        let reply = terminal.context(
            "engine connection ended before completion; check job status before retrying",
        )?;
        match &reply {
            Reply::Error { message }
            | Reply::Finished {
                success: false,
                message,
            } => bail!("{}", safe(message)),
            _ => Ok(reply),
        }
    }
}

pub async fn interrupted() {
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_output_requires_explicit_reveal_and_escapes_terminal_controls() {
        let reply = Reply::EncryptionKey {
            info: Some(pbsgui_ipc::EncryptionKeyInfo {
                key: "secret-value".into(),
                fingerprint: "fingerprint".into(),
            }),
        };
        let mut bytes = Vec::new();
        output(&reply, true, false, &mut bytes).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("secret-value"));
        assert!(text.contains("fingerprint"));
        let mut bytes = Vec::new();
        output(&reply, true, true, &mut bytes).unwrap();
        assert!(String::from_utf8(bytes).unwrap().contains("secret-value"));
        assert!(!safe("bad\x1b[2J\rname").contains('\x1b'));
    }
}
