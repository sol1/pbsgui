//! Explicit firewall actions for the saved web listener; showing never executes.
use serde::Serialize;

pub fn command(port: u16) -> String {
    format!("New-NetFirewallRule -DisplayName 'PBSGui web {port}' -Direction Inbound -Protocol TCP -LocalPort {port} -Action Allow")
}

#[derive(Serialize)]
pub struct Report {
    pub target_server: String,
    pub port: u16,
    pub success: bool,
    pub message: String,
    pub command: String,
}

pub async fn try_enable(port: u16) -> Report {
    let result = enable(port).await;
    Report {
        target_server: target_server(),
        port,
        success: result.is_ok(),
        message: result.unwrap_or_else(|error| format!("Could not enable port access: {error:#}. Copy the command and run it in elevated PowerShell on the PBSGui server.")),
        command: command(port),
    }
}

pub fn target_server() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|value| {
            value
                .chars()
                .filter(|c| !c.is_control())
                .take(255)
                .collect::<String>()
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "this PBSGui server".into())
}

#[cfg(windows)]
async fn enable(port: u16) -> anyhow::Result<String> {
    use anyhow::Context;
    let executable = std::env::current_exe()?;
    let helper = executable
        .parent()
        .context("web executable has no parent directory")?
        .join("pbsgui-engine.exe");
    anyhow::ensure!(
        helper.is_file(),
        "pbsgui-engine.exe was not found beside the web/config executable"
    );
    let mut process = tokio::process::Command::new(helper);
    process.args(["port-access", "--port", &port.to_string(), "--try-enable"]);
    process.creation_flags(0x08000000).kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(20), process.output())
        .await
        .context("firewall helper timed out")??;
    anyhow::ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(not(windows))]
async fn enable(_port: u16) -> anyhow::Result<String> {
    anyhow::bail!("automatic firewall changes require Windows")
}

#[cfg(test)]
mod tests {
    #[test]
    fn manual_rule_uses_the_configured_port_in_both_positions() {
        assert_eq!(super::command(8585),"New-NetFirewallRule -DisplayName 'PBSGui web 8585' -Direction Inbound -Protocol TCP -LocalPort 8585 -Action Allow");
        for port in [1, 8079, 65535] {
            let command = super::command(port);
            assert!(command.contains(&format!("'PBSGui web {port}'")));
            assert!(command.ends_with(&format!("-LocalPort {port} -Action Allow")));
        }
    }
}
