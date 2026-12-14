//! Windows Service Control Manager entry point (`--service`).
//!
//! SCM does not run a service like a normal process: it expects the process
//! to call `RegisterServiceCtrlHandlerEx` and report StartPending/Running,
//! and it kills services that only sit in a loop (error 1053). This module
//! does the registration, reports Running before the gateway binds, and
//! turns SCM Stop/Shutdown into cancellation of the gateway's shutdown
//! token so in-flight requests drain through the normal stop path.

use std::ffi::OsString;
use std::time::Duration;

use clap::Parser;
use tokio_util::sync::CancellationToken;
use windows_service::{
    define_windows_service,
    service::ServiceControl,
    service_control_handler, service_dispatcher,
};
use windows_service::service::{
    ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};

use crate::{run as run_gateway, Cli};

/// Must match the name `install.ps1` registers the service under.
pub const SERVICE_NAME: &str = "EzDeepAICodeProxy";

define_windows_service!(ffi_service_main, service_main);

/// Called by SCM (via `service_dispatcher::start`) on its own thread.
fn service_main(arguments: Vec<OsString>) {
    let shutdown = CancellationToken::new();
    let handler_shutdown = shutdown.clone();
    let status_handle = match service_control_handler::register(SERVICE_NAME, move |event| {
        match event {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                handler_shutdown.cancel();
                service_control_handler::ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => {
                service_control_handler::ServiceControlHandlerResult::NoError
            }
            _ => service_control_handler::ServiceControlHandlerResult::NotImplemented,
        }
    }) {
        Ok(handle) => handle,
        Err(_) => return,
    };

    let status = |state: ServiceState, exit: ServiceExitCode, checkpoint: u32| ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        exit_code: exit,
        checkpoint,
        wait_hint: Duration::from_secs(5),
        process_id: None,
    };
    let _ = status_handle.set_service_status(status(ServiceState::StartPending, ServiceExitCode::NO_ERROR, 1));

    // Rebuild the CLI from the arguments SCM handed us (`--service`,
    // `--config <path>`, ...); index 0 is the placeholder program name.
    let cli = Cli::try_parse_from(
        std::iter::once(OsString::from("ezdeepaicodeproxy")).chain(arguments.into_iter()),
    )
    .unwrap_or_else(|_| Cli {
        config: None,
        port: None,
        host: None,
        models: Vec::new(),
        reset_models: false,
        headless: true,
        service: true,
        minimized: false,
        print_config: false,
        probe: false,
        screenshot: None,
    });

    let _ = status_handle.set_service_status(status(ServiceState::Running, ServiceExitCode::NO_ERROR, 0));
    let result = run_gateway(cli, shutdown);
    let exit = if result.is_ok() {
        ServiceExitCode::NO_ERROR
    } else {
        ServiceExitCode::Win32(1)
    };
    let _ = status_handle.set_service_status(status(ServiceState::Stopped, exit, 0));
}

/// Hand this process over to SCM. Called from `main` with `--service`; this
/// blocks until the service stops and returns the process exit result.
pub fn start(_cli: Cli) -> anyhow::Result<()> {
    // The parsed CLI in `main` only decided we are a service; the real one
    // is rebuilt inside `service_main` from SCM's argument list.
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
        .map_err(|err| anyhow::anyhow!("failed to start as a Windows service: {err}"))
}
