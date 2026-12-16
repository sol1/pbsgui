//! Explicit, standalone firewall management; no listener/service/config changes.
use anyhow::Context;
use clap::Args;
use std::{
    io::{BufRead, IsTerminal, Write},
    net::SocketAddr,
    path::Path,
};

#[derive(Args)]
pub struct Options {
    /// TCP port to allow. Defaults to the configured web listener or 8079.
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    port: Option<u16>,
    /// Try to create/re-enable the rule. Requires an elevated Windows process.
    #[arg(long, conflicts_with = "show_command")]
    try_enable: bool,
    /// Print the PowerShell command only; never changes the firewall.
    #[arg(long, conflicts_with = "try_enable")]
    show_command: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    TryEnable,
    ShowCommand,
    Cancel,
}

struct Rule {
    port: u16,
    name: String,
    group: String,
}
impl Rule {
    fn new(port: u16) -> Self {
        Self {
            port,
            name: format!("PBSGui-Web-Port-{port}"),
            group: "PBSGui Engine Port Access".into(),
        }
    }
}

fn configured_port(explicit: Option<u16>, path: &Path) -> anyhow::Result<u16> {
    if let Some(port) = explicit {
        anyhow::ensure!(port != 0, "TCP port cannot be zero");
        return Ok(port);
    }
    let data = match std::fs::read(path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(8079),
        Err(error) => {
            return Err(error).context("cannot read the web port; specify --port explicitly")
        }
    };
    #[derive(serde::Deserialize)]
    struct Listener {
        listen: SocketAddr,
    }
    let listener: Listener =
        serde_json::from_slice(&data).context("invalid web listener; specify --port explicitly")?;
    anyhow::ensure!(
        listener.listen.port() != 0,
        "web listener port cannot be zero; specify --port explicitly"
    );
    Ok(listener.listen.port())
}

fn choose(reader: &mut impl BufRead, writer: &mut impl Write, port: u16) -> anyhow::Result<Action> {
    loop {
        writeln!(writer, "TCP {port}: Domain/Private networks, any remote address.\n1 Try to enable\n2 Show command\n0 Cancel")?;
        write!(writer, "Choice [2]: ")?;
        writer.flush()?;
        let mut answer = String::new();
        if reader.read_line(&mut answer)? == 0 {
            return Ok(Action::Cancel);
        }
        match answer.trim().to_ascii_lowercase().as_str() {
            "1" => return Ok(Action::TryEnable),
            "" | "2" => return Ok(Action::ShowCommand),
            "0" | "q" => return Ok(Action::Cancel),
            _ => writeln!(writer, "Choose 1, 2 or 0.")?,
        }
    }
}

fn script(rule: &Rule) -> String {
    // Only a validated numeric port and internally generated identifiers are
    // substituted. No user-supplied shell fragments or remote addresses execute.
    r#"$ErrorActionPreference = 'Stop'
$env:PSModulePath = "$PSHOME\Modules"
Import-Module "$PSHOME\Modules\NetSecurity\NetSecurity.psd1" -ErrorAction Stop
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run PowerShell as Administrator to enable port access.'
}
$name = '@@NAME@@'
$group = '@@GROUP@@'
$existing = @(Get-NetFirewallRule -PolicyStore PersistentStore -Name $name -ErrorAction SilentlyContinue)
if ($existing.Count -gt 1) { throw 'Multiple rules use this name; review them manually.' }
if ($existing.Count -eq 1) {
    if ($existing[0].Group -cne $group) { throw 'This rule name belongs to another administrator; no changes made.' }
    Set-NetFirewallRule -PolicyStore PersistentStore -Name $name -Enabled True -Direction Inbound -Action Allow -Profile Domain,Private -Protocol TCP -LocalPort @@PORT@@ -RemoteAddress Any -ErrorAction Stop | Out-Null
} else {
    New-NetFirewallRule -PolicyStore PersistentStore -Name $name -DisplayName 'PBSGui web TCP @@PORT@@' -Group $group -Enabled True -Direction Inbound -Action Allow -Profile Domain,Private -Protocol TCP -LocalPort @@PORT@@ -RemoteAddress Any -ErrorAction Stop | Out-Null
}
$rule = Get-NetFirewallRule -PolicyStore PersistentStore -Name $name -ErrorAction Stop
$ports = @($rule | Get-NetFirewallPortFilter -ErrorAction Stop)
if ($rule.Enabled -ne 'True' -or $rule.Action -ne 'Allow' -or $rule.Direction -ne 'Inbound' -or $ports.Count -ne 1 -or $ports[0].Protocol -notin @('TCP','6') -or $ports[0].LocalPort -ne '@@PORT@@') {
    throw 'The requested rule was not verified; inspect Windows Firewall policy.'
}
Write-Output 'PBSGui firewall rule ready: TCP @@PORT@@ (Domain/Private, any remote address).'
"#.replace("@@NAME@@", &rule.name).replace("@@GROUP@@", &rule.group).replace("@@PORT@@", &rule.port.to_string())
}

pub(crate) struct Execution {
    pub(crate) success: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

async fn perform<F, Fut>(action: Action, rule: &Rule, run: F) -> anyhow::Result<String>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<Execution>>,
{
    match action {
        Action::Cancel => Ok("Cancelled; no firewall changes requested.".into()),
        Action::ShowCommand => Ok(format!(
            "# Run in PowerShell as Administrator.\n\n{}",
            script(rule)
        )),
        Action::TryEnable => {
            let result = run(script(rule)).await?;
            anyhow::ensure!(
                result.success,
                "Windows Firewall command failed: {}",
                result.stderr.trim()
            );
            let expected = format!("PBSGui firewall rule ready: TCP {} ", rule.port);
            anyhow::ensure!(
                result.stdout.contains(&expected),
                "PowerShell did not confirm the requested rule"
            );
            Ok(result.stdout.trim().into())
        }
    }
}

pub async fn execute(options: Options) -> anyhow::Result<()> {
    let port = configured_port(options.port, &crate::config::config_dir().join("web.json"))?;
    let action = if options.try_enable {
        Action::TryEnable
    } else if options.show_command || !std::io::stdin().is_terminal() {
        Action::ShowCommand
    } else {
        choose(
            &mut std::io::stdin().lock(),
            &mut std::io::stdout().lock(),
            port,
        )?
    };
    let rule = Rule::new(port);
    let result = perform(action, &rule, powershell).await;
    match result {
        Ok(message) => println!("{message}"),
        Err(error) => {
            println!("Automatic setup did not complete. Review the error and run this command in elevated PowerShell:\n\n{}", script(&rule));
            return Err(error);
        }
    }
    if action != Action::Cancel {
        let prefix = if action == Action::ShowCommand {
            "# "
        } else {
            ""
        };
        println!("{prefix}This manages a standalone firewall rule only; it does not change the web listener or start services.\n{prefix}Check the listener with pbsgui-config test. From another computer: Test-NetConnection SERVER -Port {port}");
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) async fn powershell(script: String) -> anyhow::Result<Execution> {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut directory = vec![0u16; 32768];
    // SAFETY: the API receives a live writable UTF-16 buffer and its exact length.
    let length = unsafe { GetSystemDirectoryW(Some(&mut directory)) } as usize;
    anyhow::ensure!(
        length > 0 && length < directory.len(),
        "cannot locate the Windows system directory"
    );
    let executable = std::path::PathBuf::from(String::from_utf16(&directory[..length])?)
        .join("WindowsPowerShell/v1.0/powershell.exe");
    let mut command = tokio::process::Command::new(executable);
    command
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .creation_flags(0x0800_0000)
        .kill_on_drop(true); // CREATE_NO_WINDOW
    let output = tokio::time::timeout(std::time::Duration::from_secs(30), command.output())
        .await
        .context(
            "firewall command timed out; the rule may already exist, inspect it before retrying",
        )??;
    Ok(Execution {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(not(windows))]
async fn powershell(_script: String) -> anyhow::Result<Execution> {
    anyhow::bail!("automatic Windows Firewall setup is available on Windows only")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn show_cancel_and_redirected_input_never_execute_firewall_changes() {
        let rule = Rule::new(8097);
        for action in [Action::ShowCommand, Action::Cancel] {
            let output = perform(action, &rule, |_| async {
                panic!("read-only action executed a process")
            })
            .await
            .unwrap();
            assert!(!output.is_empty());
        }
        let mut output = Vec::new();
        assert_eq!(
            choose(&mut std::io::Cursor::new(b"bad\n2\n"), &mut output, 8097).unwrap(),
            Action::ShowCommand
        );
        assert_eq!(
            choose(&mut std::io::Cursor::new(b"1\n"), &mut output, 8097).unwrap(),
            Action::TryEnable
        );
        assert_eq!(
            choose(&mut std::io::Cursor::new(b""), &mut output, 8097).unwrap(),
            Action::Cancel
        );
    }
    #[tokio::test]
    async fn failures_and_missing_confirmation_are_not_reported_as_enabled() {
        let rule = Rule::new(8097);
        for (success, stdout, stderr) in [(false, "", "Access denied"), (true, "", "")] {
            assert!(perform(Action::TryEnable, &rule, |_| async move {
                Ok(Execution {
                    success,
                    stdout: stdout.into(),
                    stderr: stderr.into(),
                })
            })
            .await
            .is_err());
        }
        assert!(perform(Action::TryEnable, &rule, |_| async {
            anyhow::bail!("timeout")
        })
        .await
        .is_err());
        let output = perform(Action::TryEnable, &rule, |_| async {
            Ok(Execution {
                success: true,
                stdout:
                    "PBSGui firewall rule ready: TCP 8097 (Domain/Private, any remote address)."
                        .into(),
                stderr: String::new(),
            })
        })
        .await
        .unwrap();
        assert!(output.contains("8097"));
    }
    #[test]
    fn reads_only_a_validated_listener_port_and_explicit_port_bypasses_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("web.json");
        assert_eq!(configured_port(None, &path).unwrap(), 8079);
        std::fs::write(
            &path,
            r#"{"listen":"[::]:8097","public_url":"not a port source"}"#,
        )
        .unwrap();
        assert_eq!(configured_port(None, &path).unwrap(), 8097);
        std::fs::write(&path, r#"{"listen":"8097; invoke-unwanted-code"}"#).unwrap();
        assert!(configured_port(None, &path).is_err());
        assert_eq!(configured_port(Some(8097), &path).unwrap(), 8097);
    }
    #[test]
    fn invalid_ports_and_conflicting_actions_fail_before_execution() {
        use clap::Parser;
        for port in ["0", "65536", "8097; unwanted-command"] {
            assert!(crate::Cli::try_parse_from([
                "pbsgui-engine",
                "port-access",
                "--port",
                port,
                "--show-command"
            ])
            .is_err());
        }
        assert!(crate::Cli::try_parse_from([
            "pbsgui-engine",
            "port-access",
            "--port",
            "8097",
            "--show-command",
            "--try-enable"
        ])
        .is_err());
    }

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "requires elevated disposable Windows firewall fixture; selected by OFF-12"]
    async fn firewall_native_create_reenable_and_refuse_foreign_rule() -> anyhow::Result<()> {
        let socket = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = socket.local_addr()?.port();
        drop(socket);
        let rule = Rule {
            port,
            name: format!("PBSGui-PortTest-{}", uuid::Uuid::new_v4()),
            group: "PBSGui Port Access Tests".into(),
        };
        let prefix = "$ErrorActionPreference='Stop'; $env:PSModulePath=\"$PSHOME\\Modules\"; Import-Module \"$PSHOME\\Modules\\NetSecurity\\NetSecurity.psd1\" -ErrorAction Stop; ";
        let result: anyhow::Result<()> = async {
            perform(Action::TryEnable, &rule, powershell).await?;
            let disabled = powershell(format!("{prefix} Disable-NetFirewallRule -PolicyStore PersistentStore -Name '{}' -ErrorAction Stop | Out-Null", rule.name)).await?;
            anyhow::ensure!(disabled.success, "disable fixture failed: {}", disabled.stderr);
            perform(Action::TryEnable, &rule, powershell).await?;
            let checked = powershell(format!("{prefix} $rules=@(Get-NetFirewallRule -PolicyStore PersistentStore -Name '{}'); if ($rules.Count -ne 1 -or $rules[0].Enabled -ne 'True') {{ throw 'Rule did not re-enable idempotently.' }}; Remove-NetFirewallRule -PolicyStore PersistentStore -Name '{}' -ErrorAction Stop; New-NetFirewallRule -PolicyStore PersistentStore -Name '{}' -DisplayName 'PBSGui foreign-owner test' -Group 'Another owner' -Enabled False -Direction Inbound -Action Allow -Profile Domain,Private -Protocol TCP -LocalPort {} -ErrorAction Stop | Out-Null", rule.name, rule.name, rule.name, port)).await?;
            anyhow::ensure!(checked.success, "fixture setup failed: {}", checked.stderr);
            let refused = perform(Action::TryEnable, &rule, powershell).await;
            anyhow::ensure!(refused.as_ref().err().is_some_and(|error| error.to_string().contains("belongs to another administrator")), "foreign-rule ownership refusal was not reported");
            let preserved = powershell(format!("{prefix} $rule=Get-NetFirewallRule -PolicyStore PersistentStore -Name '{}' -ErrorAction Stop; if ($rule.Enabled -ne 'False' -or $rule.Group -cne 'Another owner') {{ throw 'Foreign fixture changed.' }}", rule.name)).await?;
            anyhow::ensure!(preserved.success, "foreign rule was changed: {}", preserved.stderr);
            Ok(())
        }.await;
        // Only this UUID-named fixture is removed, including on a failed check.
        let cleanup = powershell(format!("{prefix} $existing=Get-NetFirewallRule -PolicyStore PersistentStore -Name '{}' -ErrorAction SilentlyContinue; if ($existing) {{ Remove-NetFirewallRule -PolicyStore PersistentStore -Name '{}' -ErrorAction Stop }}; if (Get-NetFirewallRule -PolicyStore PersistentStore -Name '{}' -ErrorAction SilentlyContinue) {{ throw 'Fixture rule remains after cleanup.' }}; Write-Output 'Fixture cleaned'", rule.name, rule.name, rule.name)).await?;
        anyhow::ensure!(
            cleanup.success,
            "firewall fixture cleanup failed: {}",
            cleanup.stderr
        );
        result
    }
}
