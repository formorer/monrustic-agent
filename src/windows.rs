//! Windows service: `monrustic-agent service install|uninstall`; the service manager starts
//! `monrustic-agent --config <file> service run`. The log goes to `monrustic-agent.log` next
//! to the executable.

use std::{ffi::OsString, path::Path, sync::OnceLock, time::Duration};

use anyhow::{Context, Result};
use clap::Subcommand;
use windows_service::{
    define_windows_service,
    service::{
        ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode, ServiceInfo, ServiceStartType,
        ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

const NAME: &str = "MonrusticAgent";
static CONFIG: OnceLock<std::path::PathBuf> = OnceLock::new();

#[derive(Subcommand)]
pub enum ServiceAction {
    /// Install the agent as automatically started service.
    Install,
    /// Stop and remove the service.
    Uninstall,
    /// Run as service (used by the service manager).
    Run,
}

pub fn service(action: ServiceAction, config: &Path) -> Result<()> {
    match action {
        ServiceAction::Install => install(config),
        ServiceAction::Uninstall => uninstall(),
        ServiceAction::Run => {
            let _ = CONFIG.set(config.to_path_buf());
            service_dispatcher::start(NAME, ffi_service_main).context("starting the service dispatcher")
        }
    }
}

fn install(config: &Path) -> Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    let config = std::fs::canonicalize(config).with_context(|| format!("config file {}", config.display()))?;
    let info = ServiceInfo {
        name: NAME.into(),
        display_name: "Monrustic Agent".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: std::env::current_exe()?,
        launch_arguments: vec!["--config".into(), config.into_os_string(), "service".into(), "run".into()],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let svc = manager.create_service(&info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START)?;
    svc.set_description("Reports metrics and plugin results to the Monrustic monitoring server")?;
    svc.start::<&str>(&[])?;
    println!("Service {NAME} installed and started.");
    Ok(())
}

fn uninstall() -> Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let svc = manager.open_service(NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE)?;
    if svc.query_status()?.current_state != ServiceState::Stopped {
        let _ = svc.stop();
        for _ in 0..20 {
            if svc.query_status()?.current_state == ServiceState::Stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    svc.delete()?;
    println!("Service {NAME} removed.");
    Ok(())
}

define_windows_service!(ffi_service_main, service_main);

fn service_main(_args: Vec<OsString>) {
    if let Err(e) = run_service() {
        tracing::error!("service failed: {e:#}");
    }
}

fn status(state: ServiceState, exit_code: u32) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running {
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
        } else {
            ServiceControlAccept::empty()
        },
        exit_code: ServiceExitCode::Win32(exit_code),
        checkpoint: 0,
        wait_hint: Duration::from_secs(10),
        process_id: None,
    }
}

fn run_service() -> Result<()> {
    let config = CONFIG.get().cloned().unwrap_or_else(crate::config::default_config_path);
    let log_path = std::env::current_exe()?.with_file_name("monrustic-agent.log");
    let log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path)?;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let stop_tx = std::sync::Mutex::new(Some(stop_tx));
    let handle = service_control_handler::register(NAME, move |event| match event {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            if let Some(tx) = stop_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(());
            }
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    handle.set_service_status(status(ServiceState::Running, 0))?;

    let result = (|| {
        let cfg = crate::connection_config(&config)?;
        crate::init_logging(&cfg.logging.level, Some(log));
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
        runtime.block_on(async {
            tokio::select! {
                r = crate::agent(cfg) => r,
                _ = stop_rx => {
                    tracing::info!("service stopping");
                    Ok(())
                }
            }
        })
    })();
    handle.set_service_status(status(ServiceState::Stopped, if result.is_ok() { 0 } else { 1 }))?;
    result
}
