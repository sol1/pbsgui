//! Read-only setup discovery using explicitly pinned TLS and API-token auth.
use anyhow::Context;
use pbs_client::{ApiClient, Repository};
use pbsgui_ipc::{CertificatePreview, PbsSetup, Reply};

#[cfg(test)]
mod tests;

pub fn host(value: &str, port: u16) -> anyhow::Result<String> {
    anyhow::ensure!(port != 0, "Port must be between 1 and 65535");
    let value = value.trim().trim_start_matches('[').trim_end_matches(']');
    anyhow::ensure!(
        !value.is_empty()
            && !value
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || "/@?#\\".contains(c)),
        "Enter a hostname or IP address, without a URL path"
    );
    let authority = if value.contains(':') {
        format!("[{value}]")
    } else {
        value.to_string()
    };
    let url = reqwest::Url::parse(&format!("https://{authority}:{port}/"))
        .context("Invalid PBS host or port")?;
    Ok(url
        .host_str()
        .context("PBS host is required")?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string())
}

pub fn repository(
    connection: &PbsSetup,
    datastore: &str,
    namespace: Option<&str>,
) -> anyhow::Result<Repository> {
    let host = host(&connection.host, connection.port)?;
    for (label, value) in [
        ("User", &connection.username),
        ("Realm", &connection.realm),
        ("Token name", &connection.token_name),
    ] {
        anyhow::ensure!(
            !value.trim().is_empty()
                && !value
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || "/!:".contains(c)),
            "{label} is required and must not contain whitespace or / ! :"
        );
    }
    anyhow::ensure!(
        !connection.realm.contains('@') && !connection.token_name.contains('@'),
        "Realm and token name must be entered separately from the user"
    );
    anyhow::ensure!(
        !datastore.is_empty()
            && datastore != "."
            && datastore != ".."
            && !datastore
                .chars()
                .any(|c| c.is_control() || "/\\:".contains(c)),
        "Enter a valid datastore name"
    );
    if let Some(ns) = namespace.filter(|ns| !ns.is_empty()) {
        anyhow::ensure!(
            ns.split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
                && !ns.chars().any(|c| c.is_control() || "\\:".contains(c)),
            "Enter a namespace path such as team/project, or leave it blank for root"
        );
    }
    Ok(Repository {
        host: Some(host),
        port: Some(connection.port),
        auth_id: Some(format!(
            "{}@{}!{}",
            connection.username.trim(),
            connection.realm.trim(),
            connection.token_name.trim()
        )),
        datastore: datastore.to_string(),
        namespace: namespace.filter(|ns| !ns.is_empty()).map(str::to_owned),
    })
}

pub fn parse(repository: &str) -> anyhow::Result<Reply> {
    let repo: Repository = repository.parse()?;
    let auth = repo
        .auth_id
        .as_deref()
        .context("Repository has no API token identity; use Advanced")?;
    let (user, token_name) = auth
        .rsplit_once('!')
        .context("Repository has no API token name; use Advanced")?;
    let (username, realm) = user
        .rsplit_once('@')
        .context("Repository has no authentication realm; use Advanced")?;
    Ok(Reply::PbsRepositoryParts {
        connection: PbsSetup {
            host: host(
                repo.host
                    .as_deref()
                    .context("Repository has no host; use Advanced")?,
                repo.port(),
            )?,
            port: repo.port(),
            username: username.to_string(),
            realm: realm.to_string(),
            token_name: token_name.to_string(),
        },
        datastore: repo.datastore,
        namespace: repo.namespace,
    })
}

pub async fn preview(value: &str, port: u16) -> anyhow::Result<CertificatePreview> {
    let host = host(value, port)?;
    let der = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        pbs_client::session::preview_certificate(&host, port),
    )
    .await
    .context("PBS certificate preview timed out")??;
    crate::sql::certificate::describe(&host, port, &der)
}

pub async fn browse(
    connection: PbsSetup,
    fingerprint: String,
    secret: Option<String>,
    server_id: Option<String>,
    datastore: Option<String>,
) -> anyhow::Result<Reply> {
    let repo = repository(
        &connection,
        datastore
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("setup"),
        None,
    )?;
    let secret = match secret.filter(|s| !s.trim().is_empty()) {
        Some(secret) => secret.trim().to_string(),
        None => {
            let id = server_id.context("Enter the API token secret")?;
            let saved = crate::connstore::pbs_servers()
                .get(&id)
                .context("Saved PBS connection was not found")?;
            let previous: Repository = saved.repository.parse()?;
            anyhow::ensure!(
                previous
                    .host
                    .as_deref()
                    .and_then(|h| host(h, previous.port()).ok())
                    == repo.host
                    && previous.port() == repo.port()
                    && previous.auth_id == repo.auth_id,
                "Enter the token secret again after changing the server or token identity"
            );
            crate::secrets::get(&crate::connstore::pbs_secret_key(&id))?
                .context("No API token secret is stored")?
        }
    };
    let api = ApiClient::from_repository(&repo, &secret, &fingerprint)?;
    let operation = async {
        let datastores = api.list_datastores().await?;
        let selected = datastore
            .filter(|s| !s.is_empty())
            .or_else(|| datastores.first().cloned());
        let mut warnings = Vec::new();
        let namespaces = match &selected {
            Some(store) => match api.list_namespaces(store).await {
                Ok(names) => names,
                Err(error) => {
                    warnings.push(format!("Could not list namespaces: {error}. You can enter a namespace manually and test its permissions."));
                    Vec::new()
                }
            },
            None => Vec::new(),
        };
        Ok::<_, anyhow::Error>(Reply::PbsBrowse {
            datastores,
            namespaces,
            selected_datastore: selected,
            warnings,
        })
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(20), operation)
        .await
        .context("PBS discovery timed out")?;
    // Never echo a token secret reflected by a remote error response.
    match result {
        Ok(Reply::PbsBrowse {
            datastores,
            namespaces,
            selected_datastore,
            warnings,
        }) => Ok(Reply::PbsBrowse {
            datastores,
            namespaces,
            selected_datastore,
            warnings: warnings
                .into_iter()
                .map(|text| text.replace(&secret, "[redacted]"))
                .collect(),
        }),
        Ok(reply) => Ok(reply),
        Err(error) => Err(anyhow::anyhow!(
            format!("{error:#}").replace(&secret, "[redacted]")
        )),
    }
}
