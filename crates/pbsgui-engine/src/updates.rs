//! Explicit release checks against a selected, allowlisted repository.

pub(crate) mod preferences;

use std::time::Duration;

use anyhow::{bail, Context, Result};
use pbsgui_ipc::{AvailableRelease, ReleaseChannel, UpdateCheck};
use semver::Version;
use serde::Deserialize;

#[cfg(test)]
const RELEASES_PAGE: &str = "https://github.com/sol1/pbsgui/releases/tag/";
const MAX_BODY: usize = 2 * 1024 * 1024;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

/// This check never reads job settings, changes configuration or fetches assets.
pub async fn check(
    include_prereleases: bool,
    channel: Option<ReleaseChannel>,
) -> Result<UpdateCheck> {
    let channel = match channel {
        Some(channel) => channel,
        None => preferences::load()?,
    };
    let installed = installed_version(
        option_env!("PBSGUI_BUILD"),
        option_env!("PBSGUI_VERSION"),
        env!("CARGO_PKG_VERSION"),
    )?;
    let client = reqwest::Client::builder()
        .user_agent(concat!("pbsgui-release-check/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let endpoint = format!(
        "https://api.github.com/repos/{}/releases?per_page=100",
        channel.repository()
    );
    fetch_from_channel(&client, &endpoint, &installed, include_prereleases, channel).await
}

fn installed_version(
    build: Option<&str>,
    version: Option<&str>,
    fallback: &str,
) -> Result<Version> {
    // Release builds include the complete prerelease tag in PBSGUI_BUILD, while
    // PBSGUI_VERSION may be reduced to a numeric Windows product version.
    [
        build.and_then(|s| s.split_whitespace().next()),
        version,
        Some(fallback),
    ]
    .into_iter()
    .flatten()
    .find_map(|s| Version::parse(s.trim_start_matches('v')).ok())
    .context("engine build has no semantic version")
}

async fn fetch_from_channel(
    client: &reqwest::Client,
    endpoint: &str,
    installed: &Version,
    include_prereleases: bool,
    channel: ReleaseChannel,
) -> Result<UpdateCheck> {
    let mut response = client
        .get(endpoint)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .context("could not contact GitHub for a release check")?;
    // error_for_status does not reject redirects; none are expected here.
    if !response.status().is_success() {
        bail!("GitHub release check returned HTTP {}", response.status());
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_BODY as u64)
    {
        bail!("GitHub release response exceeds the 2 MiB limit");
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.context("reading GitHub releases")? {
        if chunk.len() > MAX_BODY - body.len() {
            bail!("GitHub release response exceeds the 2 MiB limit");
        }
        body.extend_from_slice(&chunk);
    }
    select_from_channel(&body, installed, include_prereleases, channel)
}

fn select_from_channel(
    body: &[u8],
    installed: &Version,
    include_prereleases: bool,
    channel: ReleaseChannel,
) -> Result<UpdateCheck> {
    let source_switch = channel != ReleaseChannel::from_prerelease(installed.pre.as_str());
    let releases: Vec<Release> =
        serde_json::from_slice(body).context("GitHub returned an invalid release list")?;
    let mut newest: Option<(Version, String)> = None;
    for release in releases {
        if release.draft || release.tag_name.len() > 128 {
            continue;
        }
        let tag = &release.tag_name;
        let Ok(version) = Version::parse(tag.strip_prefix('v').unwrap_or(tag)) else {
            continue;
        };
        if channel != ReleaseChannel::from_prerelease(version.pre.as_str())
            || (!include_prereleases && (release.prerelease || !version.pre.is_empty()))
            || (!source_switch && !version.cmp_precedence(installed).is_gt())
        {
            continue;
        }
        if newest
            .as_ref()
            .is_none_or(|(v, _)| version.cmp_precedence(v).is_gt())
        {
            newest = Some((version, release.tag_name));
        }
    }
    Ok(UpdateCheck {
        channel,
        source_switch,
        installed_version: installed.to_string(),
        include_prereleases,
        available: newest.map(|(version, tag)| AvailableRelease {
            version: version.to_string(),
            // Never use an arbitrary html_url supplied by the remote response.
            url: format!(
                "https://github.com/{}/releases/tag/{tag}",
                channel.repository()
            ),
        }),
    })
}

#[cfg(test)]
async fn fetch(
    client: &reqwest::Client,
    endpoint: &str,
    installed: &Version,
    prereleases: bool,
) -> Result<UpdateCheck> {
    fetch_from_channel(
        client,
        endpoint,
        installed,
        prereleases,
        ReleaseChannel::Original,
    )
    .await
}

#[cfg(test)]
fn select_release(body: &[u8], installed: &Version, prereleases: bool) -> Result<UpdateCheck> {
    select_from_channel(body, installed, prereleases, ReleaseChannel::Original)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn select(releases: serde_json::Value, installed: &str, prereleases: bool) -> UpdateCheck {
        select_release(
            &serde_json::to_vec(&releases).unwrap(),
            &Version::parse(installed).unwrap(),
            prereleases,
        )
        .unwrap()
    }

    fn release(tag: &str) -> serde_json::Value {
        serde_json::json!({"tag_name":tag,"draft":false,"prerelease":false})
    }

    #[test]
    fn selects_highest_version_not_api_order_and_ignores_build_metadata() {
        let check = select(
            serde_json::json!([
                release("v1.2.0"),
                release("v1.10.0"),
                release("v1.3.0"),
                release("not-a-version")
            ]),
            "1.1.0",
            false,
        );
        let candidate = check.available.unwrap();
        assert_eq!(candidate.version, "1.10.0");
        assert_eq!(
            candidate.url,
            "https://github.com/sol1/pbsgui/releases/tag/v1.10.0"
        );
        assert!(select(
            serde_json::json!([release("v1.2.0+different")]),
            "1.2.0+installed",
            false
        )
        .available
        .is_none());
        assert!(
            select(serde_json::json!([release("v1.1.0")]), "1.2.0", false)
                .available
                .is_none()
        );
    }

    #[test]
    fn prereleases_require_explicit_opt_in_and_stable_beats_rc() {
        let mut flagged = release("v3.0.0");
        flagged["prerelease"] = true.into();
        let mut draft = release("v9.0.0");
        draft["draft"] = true.into();
        let releases = serde_json::json!([
            release("v1.0.0"),
            release("v2.0.0-rc.2"),
            release("v2.0.0-rc.10"),
            draft,
            flagged
        ]);
        assert_eq!(
            select(releases.clone(), "0.9.0", false)
                .available
                .unwrap()
                .version,
            "1.0.0"
        );
        assert_eq!(
            select(releases, "0.9.0", true).available.unwrap().version,
            "3.0.0"
        );
        assert_eq!(
            select(
                serde_json::json!([release("v2.0.0-rc.10"), release("v2.0.0-rc.2")]),
                "2.0.0-rc.3",
                true
            )
            .available
            .unwrap()
            .version,
            "2.0.0-rc.10"
        );
        assert_eq!(
            select(serde_json::json!([release("v2.0.0")]), "2.0.0-rc.10", false)
                .available
                .unwrap()
                .version,
            "2.0.0"
        );
    }

    #[test]
    fn build_identity_keeps_prerelease_and_falls_back_for_dev_builds() {
        assert_eq!(
            installed_version(Some("0.3.0-rc.8 (abcd123)"), Some("0.3.0"), "0.0.1")
                .unwrap()
                .to_string(),
            "0.3.0-rc.8"
        );
        assert_eq!(
            installed_version(Some("invalid"), Some("0.3.0"), "0.0.1")
                .unwrap()
                .to_string(),
            "0.3.0"
        );
        assert_eq!(
            installed_version(None, None, "0.0.1").unwrap().to_string(),
            "0.0.1"
        );
    }

    #[test]
    fn rejects_bad_payloads_and_never_uses_remote_links() {
        for bad in [
            b"not json".as_slice(),
            b"{}",
            b"[{\"tag_name\":\"v1.0.0\"}]",
        ] {
            assert!(select_release(bad, &Version::new(0, 0, 1), false).is_err());
        }
        let mut remote = release("v1.0.0");
        remote["html_url"] = "https://example.invalid/installer.exe".into();
        let check = select(
            serde_json::json!([remote, release("v2.0.0/../../bad")]),
            "0.0.1",
            false,
        );
        assert_eq!(
            check.available.unwrap().url,
            format!("{RELEASES_PAGE}v1.0.0")
        );
        assert!(select(serde_json::json!([]), "0.0.1", false)
            .available
            .is_none());
    }

    #[test]
    fn sources_are_isolated_and_channel_changes_can_offer_lower_numbered_releases() {
        let payload = serde_json::to_vec(&serde_json::json!([
            release("v0.4.0-cs.rc.12"),
            release("v0.4.0-cormier-core.5"),
            release("v0.3.0"),
            release("v99.0.0")
        ]))
        .unwrap();
        let installed = Version::parse("0.4.0-cs.rc.13").unwrap();
        let original =
            select_from_channel(&payload, &installed, true, ReleaseChannel::Original).unwrap();
        assert!(original.source_switch);
        assert_eq!(original.available.unwrap().version, "99.0.0");
        let cs = select_from_channel(&payload, &Version::new(0, 4, 0), true, ReleaseChannel::Cs)
            .unwrap();
        assert!(cs.source_switch);
        assert_eq!(
            cs.available.unwrap().url,
            "https://github.com/Cormier-Solutions-LLC/pbsgui/releases/tag/v0.4.0-cs.rc.12"
        );
        let same = select_from_channel(&payload, &installed, true, ReleaseChannel::Cs).unwrap();
        assert!(!same.source_switch);
        assert!(same.available.is_none());
        let lower = select_from_channel(
            &serde_json::to_vec(&serde_json::json!([release("v0.3.0")])).unwrap(),
            &installed,
            false,
            ReleaseChannel::Original,
        )
        .unwrap();
        assert_eq!(lower.available.unwrap().version, "0.3.0");
        assert!(
            select_from_channel(&payload, &installed, false, ReleaseChannel::Cs)
                .unwrap()
                .available
                .is_none()
        );
        assert!(select_from_channel(
            &serde_json::to_vec(&serde_json::json!([release("v0.4.0")])).unwrap(),
            &installed,
            true,
            ReleaseChannel::Cs
        )
        .unwrap()
        .available
        .is_none());
    }

    async fn fixture(response: Vec<u8>, delay: Duration) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0; 2048];
            let _ = socket.read(&mut buf).await;
            tokio::time::sleep(delay).await;
            let _ = socket.write_all(&response).await;
        });
        (endpoint, task)
    }

    #[tokio::test]
    async fn http_errors_redirects_bad_json_and_body_limits_fail() {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        for response in [
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n".into(),
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1\r\nContent-Length: 0\r\n\r\n"
                .into(),
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".into(),
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                MAX_BODY + 1
            ),
            format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{}",
                "x".repeat(MAX_BODY + 1)
            ),
        ] {
            let (endpoint, task) = fixture(response.into_bytes(), Duration::ZERO).await;
            assert!(fetch(&client, &endpoint, &Version::new(0, 0, 1), false)
                .await
                .is_err());
            task.abort();
        }
        let (endpoint, task) = fixture(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n[]".to_vec(),
            Duration::ZERO,
        )
        .await;
        assert!(fetch(&client, &endpoint, &Version::new(0, 0, 1), false)
            .await
            .unwrap()
            .available
            .is_none());
        task.await.unwrap();
    }

    #[tokio::test]
    async fn slow_server_times_out() {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(100))
            .build()
            .unwrap();
        let (endpoint, task) = fixture(Vec::new(), Duration::from_secs(5)).await;
        assert!(fetch(&client, &endpoint, &Version::new(0, 0, 1), false)
            .await
            .is_err());
        task.abort();
    }
}
