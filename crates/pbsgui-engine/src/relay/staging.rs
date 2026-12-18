//! Native file operations: an authenticated proxy can name only UUID.bak/trn,
//! never an arbitrary filesystem path. Local administrators choose the root.
use super::proto::{write_control, write_data, ControlMsg, StageAction};
use anyhow::{ensure, Context};
use pbsgui_ipc::SqlStaging;

fn path() -> std::path::PathBuf {
    crate::config::config_dir().join("relay-staging.json")
}
pub fn configure(directory: String, writer_identities: Vec<String>) -> anyhow::Result<()> {
    crate::config::ensure_dirs()?;
    ensure!(
        std::path::Path::new(&directory).is_absolute(),
        "Use an absolute dedicated staging path"
    );
    let stage = SqlStaging {
        sql_path: directory.clone(),
        read_path: directory,
        databases: vec![],
        log_backups: false,
        follow_primary: false,
        writer_identities,
    };
    println!("{}", crate::sql::native::setup_commands(&stage));
    crate::signed::write_atomic(&path(), &serde_json::to_vec_pretty(&stage)?)?;
    println!("Saved local relay staging configuration. Apply/review the displayed ACL commands before backing up. The proxy cannot change this root.");
    Ok(())
}
pub async fn serve(
    stream: &mut tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
    action: StageAction,
    file: &str,
) -> anyhow::Result<u64> {
    let _configuration = super::managed_agent::STAGING_GATE.read().await;
    let bytes=std::fs::read(path()).context("Configure native staging locally: pbsgui-engine relay staging --directory PATH --writer SQL_SERVICE_IDENTITY")?;
    ensure!(
        bytes.len() < 65536,
        "Relay staging configuration is too large"
    );
    let stage: SqlStaging = serde_json::from_slice(&bytes)?;
    let (id, ext) = file
        .rsplit_once('.')
        .context("Invalid operation filename")?;
    ensure!(
        uuid::Uuid::parse_str(id)?.to_string() == id && matches!(ext, "bak" | "trn"),
        "Only canonical operation filenames are allowed"
    );
    let target = crate::sql::native::confined(std::path::Path::new(&stage.read_path), file)?;
    let mut size = 0;
    let mut sha256 = String::new();
    let mut free = 0;
    match action {
        StageAction::Prepare => {
            free = crate::sql::native::staging_preflight(&stage).await?["free_bytes"]
                .as_u64()
                .unwrap_or(0);
            ensure!(!target.exists(), "Staging operation already exists");
        }
        StageAction::Info | StageAction::Read => {
            let p = target.clone();
            (size, sha256) =
                tokio::task::spawn_blocking(move || crate::sql::native::file_info(&p)).await??;
            ensure!(size > 0, "Staged SQL file is empty");
        }
        StageAction::Remove => {
            if target.exists() {
                std::fs::remove_file(&target)?;
            }
        }
    }
    write_control(
        stream,
        &ControlMsg::StageInfo {
            sql_root: stage.sql_path,
            free_bytes: free,
            bytes: size,
            sha256,
        },
    )
    .await?;
    if action == StageAction::Read {
        use tokio::io::AsyncReadExt;
        let mut file = tokio::fs::File::from_std(crate::sql::native::open_staged(&target)?);
        let mut buffer = vec![0; 256 * 1024];
        let mut count = 0;
        loop {
            let n = file.read(&mut buffer).await?;
            if n == 0 {
                break;
            }
            write_data(stream, &buffer[..n]).await?;
            count += n as u64;
        }
        ensure!(count == size, "Staged file changed during transfer");
    }
    write_control(
        stream,
        &ControlMsg::End {
            ok: true,
            error: None,
        },
    )
    .await?;
    Ok(size)
}
