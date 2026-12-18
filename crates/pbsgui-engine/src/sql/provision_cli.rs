//! Runs under the invoking desktop/CLI Windows identity; no credential files are created.
use anyhow::{ensure, Context};
use pbsgui_ipc::{Reply, Request, UserRole};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    session_token: String,
    request: Request,
}
async fn query(socket: &str, request: Request) -> anyhow::Result<Reply> {
    let name = pbsgui_ipc::socket_name(socket)?;
    let mut reply = None;
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        pbsgui_ipc::send_request(name, &request, |r| {
            if r.is_terminal() {
                reply = Some(r)
            }
        }),
    )
    .await??;
    match reply.context("Engine returned no completion")? {
        Reply::Error { message } => anyhow::bail!(message),
        reply => Ok(reply),
    }
}
pub async fn run(socket: &str) -> anyhow::Result<()> {
    let mut bytes = Vec::new();
    tokio::io::stdin()
        .take(512 * 1024)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes.len() < 512 * 1024, "Provisioning input is too large");
    let input: Input = serde_json::from_slice(&bytes)?;
    let current = query(
        socket,
        Request::Authenticated {
            token: input.session_token.clone(),
            request: Box::new(Request::AuthWhoami),
        },
    )
    .await?;
    ensure!(
        matches!(current,Reply::AuthUser{ref user}if matches!(user.role,UserRole::Admin|UserRole::Config)),
        "Config or Admin application credentials are required before SQL provisioning"
    );
    query(
        socket,
        Request::Authenticated {
            token: input.session_token.clone(),
            request: Box::new(Request::ListSqlConnections),
        },
    )
    .await?;
    let policy = query(
        socket,
        Request::Authenticated {
            token: input.session_token.clone(),
            request: Box::new(Request::GetTlsSettings),
        },
    )
    .await?;
    if let Reply::TlsSettings {
        ignore_certificate_errors,
    } = policy
    {
        pbsgui_core::tls::use_engine_policy(ignore_certificate_errors);
    }
    if let Request::SqlProvisionApply { ref plan, .. } = input.request {
        let state = query(
            socket,
            Request::Authenticated {
                token: input.session_token.clone(),
                request: Box::new(Request::ListSqlPending),
            },
        )
        .await?;
        let Reply::SqlPending { operations } = state else {
            anyhow::bail!("Pending state unavailable")
        };
        ensure!(
            !operations
                .iter()
                .any(|p| p["connection_id"].as_str() == Some(plan.connection.id.as_str())),
            "Retry pending SQL backups before provisioning this profile"
        );
    }
    let result = match input.request {
        Request::SqlProvisionPreview { plan, provision } => {
            super::provision::preview(&plan, &provision, true)
                .await
                .map(|view| Reply::SqlProvisionPreview { view })
        }
        Request::SqlProvisionApply {
            plan,
            provision,
            preview_token,
            confirmed,
        } => {
            if plan.repair_metadata {
                super::provision::repair_metadata(
                    &plan,
                    &provision,
                    &preview_token,
                    confirmed,
                    true,
                )
                .await
            } else {
                match super::provision::apply(&plan, &provision, &preview_token, confirmed, true)
                    .await
                {
                    Ok(applied) => {
                        let connection = applied.connection.clone();
                        let message = applied.message;
                        let saved = query(
                            socket,
                            Request::Authenticated {
                                token: input.session_token,
                                request: Box::new(Request::SaveSqlConnection {
                                    connection: applied.connection,
                                    secret: applied.password,
                                }),
                            },
                        )
                        .await;
                        match saved{Ok(Reply::Saved{..})=>Ok(Reply::SqlProvisioned{connection,message}),Ok(_)=>Err(anyhow::anyhow!("SQL users/login were created, but connection saving was not confirmed. Review the partial result; do not reset existing passwords.")),Err(e)=>Err(e.context("SQL users/login were created but runtime credentials could not be saved. Review newly created unused users/login before retrying; never reset/adopt existing accounts automatically"))}
                    }
                    Err(e) => Err(e),
                }
            }
        }
        _ => Err(anyhow::anyhow!(
            "Only provisioning preview/apply is accepted by the invoking-user helper"
        )),
    };
    let reply = result.unwrap_or_else(|e| Reply::Error {
        message: format!("{e:#}"),
    });
    let mut out = tokio::io::stdout();
    out.write_all(&serde_json::to_vec(&reply)?).await?;
    out.write_all(b"\n").await?;
    out.flush().await?;
    Ok(())
}
