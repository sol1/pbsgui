use crate::{
    config::{self, Config},
    ServiceAction,
};
use std::{
    ffi::OsString,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_service::{
    service::{
        Service, ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl,
        ServiceExitCode, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

const NAME: &str = "pbsgui-web";

fn wait(service: &Service, desired: ServiceState) -> anyhow::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = service.query_status()?;
        if status.current_state == desired {
            return Ok(());
        }
        if desired == ServiceState::Running && status.current_state == ServiceState::Stopped {
            anyhow::bail!("web service stopped during startup ({:?}); check the configuration, certificate and port", status.exit_code);
        }
        if Instant::now() >= deadline {
            anyhow::bail!("timed out waiting for web service to become {desired:?}");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn manage(action: ServiceAction) -> anyhow::Result<()> {
    if matches!(action, ServiceAction::Run) {
        service_dispatcher::start(NAME, ffi_service_main)?;
        return Ok(());
    }
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT
            | if matches!(action, ServiceAction::Install) {
                ServiceManagerAccess::CREATE_SERVICE
            } else {
                ServiceManagerAccess::empty()
            },
    )?;
    let access = ServiceAccess::QUERY_STATUS
        | match action {
            ServiceAction::Status => ServiceAccess::empty(),
            ServiceAction::Start => ServiceAccess::START,
            ServiceAction::Stop => ServiceAccess::STOP,
            ServiceAction::Restart => ServiceAccess::STOP | ServiceAccess::START,
            ServiceAction::Uninstall => ServiceAccess::STOP | ServiceAccess::DELETE,
            _ => ServiceAccess::CHANGE_CONFIG,
        };
    if matches!(action, ServiceAction::Install) {
        Config::load(&config::default_path())?;
        let binary = std::env::current_exe()?.with_file_name("pbsgui-web.exe");
        if !binary.is_file() {
            anyhow::bail!("place pbsgui-web.exe beside pbsgui-config.exe before installing");
        }
        let info = ServiceInfo {
            name: NAME.into(),
            display_name: "PBSGui web interface".into(),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: binary,
            launch_arguments: vec!["service".into(), "run".into()],
            // The engine owns backup jobs and secrets. Stop/start of the web
            // service never stops the engine or its scheduler.
            dependencies: vec![windows_service::service::ServiceDependency::Service(
                "pbsgui-engine".into(),
            )],
            account_name: None,
            account_password: None,
        };
        match manager.create_service(&info, access) {
            Ok(service) => {
                service.set_description(
                    "Authenticated PBSGui web management for Windows Server Core.",
                )?;
            }
            Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(1073) => {
                manager.open_service(NAME, access)?.change_config(&info)?;
            }
            Err(e) => return Err(e.into()),
        }
        println!("Web service installed for automatic startup. Use service start to start it.");
        return Ok(());
    }
    let service = manager.open_service(NAME, access)?;
    if matches!(action, ServiceAction::Status) {
        println!("{NAME}: {:?}", service.query_status()?.current_state);
        return Ok(());
    }
    if matches!(
        action,
        ServiceAction::Stop | ServiceAction::Restart | ServiceAction::Uninstall
    ) {
        let state = service.query_status()?.current_state;
        if state != ServiceState::Stopped {
            if state != ServiceState::StopPending {
                service.stop()?;
            }
            wait(&service, ServiceState::Stopped)?;
        }
    }
    if matches!(action, ServiceAction::Uninstall) {
        service.delete()?;
    }
    if matches!(action, ServiceAction::Start | ServiceAction::Restart) {
        if !Config::load(&config::default_path())?.enabled {
            anyhow::bail!("web interface is disabled; enable it with pbsgui-config");
        }
        if service.query_status()?.current_state != ServiceState::Running {
            service.start::<&str>(&[])?;
            wait(&service, ServiceState::Running)?;
        }
    }
    println!("Web service command completed.");
    Ok(())
}

windows_service::define_windows_service!(ffi_service_main, service_main);

fn service_main(_args: Vec<OsString>) {
    if let Err(e) = run() {
        tracing::error!("web service failed: {e:#}");
    }
}

fn run() -> anyhow::Result<()> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = Mutex::new(Some(tx));
    let status = service_control_handler::register(NAME, move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    let report = |state, code| {
        status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running {
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: if state == ServiceState::StartPending {
                1
            } else {
                0
            },
            wait_hint: if state == ServiceState::StartPending {
                Duration::from_secs(10)
            } else {
                Duration::default()
            },
            process_id: None,
        })
    };
    let result = (|| -> anyhow::Result<()> {
        report(ServiceState::StartPending, 0)?;
        pbsgui_core::config::ensure_dirs()?;
        let mut config = Config::load(&config::default_path())?;
        let runtime = tokio::runtime::Runtime::new()?;
        runtime.block_on(async {
            crate::tls::prepare(&mut config, &config::default_path()).await?;
            let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
            let server = crate::server::serve_with_ready(config, Some(ready_tx));
            tokio::pin!(server);
            tokio::select! {
                result = &mut server => return result,
                ready = ready_rx => ready.map_err(|_| anyhow::anyhow!("web listener failed to start"))?,
            }
            // Announce Running only after the socket and TLS configuration exist.
            report(ServiceState::Running, 0)?;
            tokio::select! {
                result = &mut server => result,
                _ = rx => Ok(()),
            }
        })
    })();
    report(ServiceState::Stopped, if result.is_ok() { 0 } else { 1 })?;
    result
}
