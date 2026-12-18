//! Windows Service: install/uninstall and run the engine under the SCM as
//! LocalSystem, so scheduled backups run unattended (surviving logoff and
//! reboot). The GUI is a separate, unprivileged process that connects to it.

#![cfg(windows)]

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use windows_service::service::{
    ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
    ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_dispatcher;
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

use crate::jobstore::JobStore;

const SERVICE_NAME: &str = "pbsgui-engine";
const SERVICE_DISPLAY: &str = "pbsgui backup engine";
const SERVICE_TYPE: ServiceType = ServiceType::OWN_PROCESS;

/// Register the service with the SCM (binary = this exe, args `service run`,
/// auto-start, LocalSystem) and start it. Idempotent.
pub fn install() -> anyhow::Result<()> {
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;

    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(SERVICE_DISPLAY),
        service_type: SERVICE_TYPE,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: std::env::current_exe()?,
        launch_arguments: vec![OsString::from("service"), OsString::from("run")],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };

    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS;
    let service = match manager.create_service(&info, access) {
        Ok(service) => {
            let _ = service
                .set_description("Runs scheduled pbsgui backups to a Proxmox Backup Server.");
            service
        }
        // Already installed: open it and (re)start below.
        Err(_) => manager.open_service(
            SERVICE_NAME,
            ServiceAccess::START | ServiceAccess::QUERY_STATUS,
        )?,
    };
    let _ = service.start::<&str>(&[]); // ignore "already running"
    Ok(())
}

/// Stop and remove the service. Idempotent (no-op if not installed).
pub fn uninstall() -> anyhow::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let access = ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS;
    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(service) => service,
        Err(_) => return Ok(()),
    };
    let _ = service.stop(); // best effort
                            // Wait for the engine to actually stop so its exe is unlocked (an installer can
                            // then overwrite it during an in-place upgrade). Bounded to ~10s.
    for _ in 0..50 {
        match service.query_status() {
            Ok(status) if status.current_state == ServiceState::Stopped => break,
            Ok(_) => std::thread::sleep(Duration::from_millis(200)),
            Err(_) => break,
        }
    }
    service.delete()?;
    Ok(())
}

windows_service::define_windows_service!(ffi_service_main, service_main);

/// Entry point for `pbsgui-engine service run` (invoked by the SCM).
pub fn run() -> anyhow::Result<()> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)?;
    Ok(())
}

fn service_main(_arguments: Vec<OsString>) {
    if let Err(e) = run_service_loop() {
        tracing::error!("service stopped with error: {e}");
    }
}

fn run_service_loop() -> anyhow::Result<()> {
    let (shutdown_tx, mut shutdown_rx) = tokio::sync::mpsc::unbounded_channel::<()>();

    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = shutdown_tx.send(());
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let status_handle = service_control_handler::register(SERVICE_NAME, handler)?;

    status_handle.set_service_status(ServiceStatus {
        service_type: SERVICE_TYPE,
        current_state: ServiceState::StartPending,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 1,
        wait_hint: Duration::from_secs(10),
        process_id: None,
    })?;

    // Restrict the config directory's ACL before reading anything from it, so a
    // file an unprivileged user may have planted cannot drive this LocalSystem
    // service, then re-harden on every start.
    let result = (|| -> anyhow::Result<()> {
        crate::config::ensure_dirs()?;
        crate::configuration::apply_pending()?;
        let runtime = tokio::runtime::Runtime::new()?;
        status_handle.set_service_status(ServiceStatus {
            service_type: SERVICE_TYPE,
            current_state: ServiceState::Running,
            controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        })?;
        runtime.block_on(async move {
            if crate::relay::managed_agent::enabled() {
                tokio::select! {
                    result=crate::relay::managed_agent::run()=>result?,
                    _=shutdown_rx.recv()=>{},
                }
                return Ok(());
            }
            let store = Arc::new(JobStore::load());
            tokio::select! {
                result = crate::run_engine(store, pbsgui_ipc::DEFAULT_SOCKET) => result?,
                _ = shutdown_rx.recv() => {},
            }
            Ok(())
        })
    })();

    status_handle.set_service_status(ServiceStatus {
        service_type: SERVICE_TYPE,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: if result.is_ok() {
            ServiceExitCode::Win32(0)
        } else {
            ServiceExitCode::ServiceSpecific(1)
        },
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    })?;
    result
}
