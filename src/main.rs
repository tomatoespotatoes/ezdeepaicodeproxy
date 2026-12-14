//! deeplane: gateway plus desktop control room.
//!
//! Built as a GUI binary so double-clicking it never leaves a console window
//! behind. Flags that print (`--probe`, `--print-config`, `--headless`) allocate
//! a console for themselves first, which is what keeps the CLI usable.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//!
//! One process serves three client dialects and owns the window. `--headless`
//! runs it as a plain service, which is what a machine-worker or a task
//! scheduler wants.

use std::net::SocketAddr;
use std::sync::Arc;

use clap::Parser;

use deeplane::config::{Config, Estimator};
use deeplane::http::AppState;
#[cfg(feature = "egui-ui")]
use deeplane::autostart;
use deeplane::keys;
use deeplane::lane::Lane;
use deeplane::store::Store;

#[cfg(windows)]
mod service;
#[cfg(feature = "egui-ui")]
use deeplane::ui::{self, UiOptions};

#[derive(Debug, Parser)]
#[command(
    name = "deeplane",
    version,
    about = "Honest gateway and control room for the DeepAI Code lane"
)]
struct Cli {
    /// Path to deeplane.toml (defaults to ./deeplane.toml when present)
    #[arg(long)]
    config: Option<std::path::PathBuf>,

    /// Port to listen on
    #[arg(long)]
    port: Option<u16>,

    /// Address to bind
    #[arg(long)]
    host: Option<String>,

    /// Expose exactly these model ids (repeatable)
    #[arg(long = "model")]
    models: Vec<String>,

    /// Ignore the stored model switches and expose every free model
    #[arg(long)]
    reset_models: bool,

    /// Run without a window
    #[arg(long)]
    headless: bool,

    /// Run as a Windows service (started by the Service Control Manager;
    /// install.ps1 registers the service with this flag). Implies headless:
    /// logs go to a file next to the exe, stops happen on SCM Stop, and the
    /// listener binds exactly the configured port (6967 by default).
    #[arg(long)]
    service: bool,

    /// Start hidden in the tray
    #[arg(long)]
    minimized: bool,

    /// Print the effective configuration and exit
    #[arg(long)]
    print_config: bool,

    /// Fetch the catalog once, print it, and exit
    #[arg(long)]
    probe: bool,

    /// Render one frame to a PNG and exit (UI review)
    #[arg(long)]
    screenshot: Option<std::path::PathBuf>,
}

fn main() -> anyhow::Result<()> {
    allocate_console_if_needed();
    let cli = Cli::parse();

    // A real Windows service, not just a renamed exe: SCM starts us with
    // `--service`, and we must answer its control handler (StartPending ->
    // Running, Stop/Shutdown -> graceful exit) or SCM reports error 1053
    // ("did not respond to the start or control request in a timely fashion").
    #[cfg(windows)]
    if cli.service {
        return crate::service::start(cli);
    }
    #[cfg(not(windows))]
    if cli.service {
        return Err(anyhow::anyhow!("--service is Windows-only"));
    }

    run(cli, tokio_util::sync::CancellationToken::new())
}

fn run(cli: Cli, shutdown: tokio_util::sync::CancellationToken) -> anyhow::Result<()> {
    if cli.service {
        // Services start in System32; the shipped layout keeps its config,
        // store and logs next to the exe, so work from there.
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let _ = std::env::set_current_dir(dir);
            }
        }
    }
    init_tracing(cli.service);

    let (mut cfg, config_path, overrides) = Config::load(cli.config.as_deref())?;
    if let Some(port) = cli.port {
        cfg.server.port = port;
    }
    if let Some(host) = cli.host {
        cfg.server.host = host;
    }
    if !cli.models.is_empty() {
        cfg.lane.pinned_models = Some(cli.models.clone());
    }
    if cli.headless || cli.service {
        cfg.server.open_browser = false;
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("deeplane")
        .build()?;

    let boot_cfg = cfg.clone();
    let reset_models = cli.reset_models;
    let (state, notes) = runtime.block_on(async move {
        let mut notes = Vec::new();
        let store = Store::open(boot_cfg.store_path()).await?;
        notes.push(format!("store {}", store.path().display()));
        for note in keys::bootstrap(&boot_cfg, &store).await? {
            notes.push(format!("keys  {note}"));
        }
        let lane = Lane::new(&boot_cfg.lane, boot_cfg.machine())?;
        let state = AppState::new(boot_cfg.clone(), store, lane);
        state.load_runtime().await?;
        if reset_models {
            let catalog = state.catalog().await;
            state.set_tier_prefs(&catalog, true, true).await?;
            state.set_tier_prefs(&catalog, false, false).await?;
            notes.push("models reset to tier defaults".into());
        }
        Ok::<_, anyhow::Error>((state, notes))
    })?;

    match &config_path {
        Some(path) => println!("config     {}", path.display()),
        None => println!("config     defaults (no deeplane.toml found)"),
    }
    for over in &overrides {
        println!("env        {}={}", over.name, over.value);
    }
    for note in &notes {
        println!("{note}");
    }

    let (context_cap, output_cap) = runtime.block_on(state.effective_caps());
    println!(
        "cap        ctx={} out={} (guard {})",
        context_cap,
        output_cap,
        if context_cap == 0 { "disabled" } else { "active" }
    );
    println!(
        "estimator  {}",
        match cfg.guard.estimator {
            Estimator::Bpe => "bpe:cl100k_base",
            Estimator::Heuristic => "heuristic",
        }
    );
    println!(
        "lane       {} (theos {})",
        cfg.lane.origin, cfg.lane.lane_version
    );
    println!(
        "machine    {}",
        if state.lane.machine().is_some() {
            "fingerprint known"
        } else {
            "NOT derived - /theos may answer 403"
        }
    );

    let catalog_note = runtime.block_on(state.refresh_catalog());
    match catalog_note {
        Ok(catalog) => println!(
            "catalog    {} models, {} free",
            catalog.cards.len(),
            catalog.free().len()
        ),
        Err(err) => println!("catalog    unavailable: {err}"),
    }

    if cli.print_config {
        println!("\n{}", toml::to_string_pretty(&cfg)?);
        runtime.block_on(state.server.stop());
        return Ok(());
    }
    if cli.probe {
        let catalog = runtime.block_on(state.catalog());
        for card in catalog.cards.iter().take(60) {
            println!(
                "{:<24} free={:<5} theos={:<6} claimed_ctx={:<8} delivered={:<8} out={}",
                card.id,
                card.is_free(),
                card.premier,
                card.context_window.unwrap_or(0),
                card.advertised_context(context_cap).unwrap_or(0),
                card.max_tokens.unwrap_or(0)
            );
        }
        runtime.block_on(state.server.stop());
        return Ok(());
    }

    let bind_host = cfg.server.host.clone();
    let bind_port = cfg.server.port;
    let bound: SocketAddr = runtime.block_on(async {
        match state.server.start(state.clone(), &bind_host, bind_port).await {
            Ok(addr) => Ok(addr),
            Err(err) => {
                // A port that is already taken by our previous instance is the
                // single most likely start-up failure; say so plainly.
                eprintln!("cannot start the listener: {err}");
                Err(err)
            }
        }
    })?;

    println!();
    println!("  listening      http://{bound}");
    println!("  OpenAI base    http://{bound}/v1");
    println!("  Anthropic base http://{bound}");
    println!("  DeepAI native  http://{bound}/deepai_code/...");
    if cfg.server.gateway_token.is_some() {
        println!("  gateway token  required");
    } else {
        println!("  gateway token  not required (local only)");
    }
    println!();

    // The UI and the background tasks spawn onto this runtime from the main
    // thread, which only works inside a runtime context.
    let _runtime_guard = runtime.enter();
    spawn_balance_refresh(state.clone());

    if cli.headless || cli.service {
        if cli.service {
            println!("  service running; stop via the Service Control Manager");
        } else {
            println!("  headless; ctrl-c to stop");
        }
        runtime.block_on(async move {
            tokio::select! {
                _ = shutdown.cancelled() => {}
                _ = async {
                    let _ = tokio::signal::ctrl_c().await;
                } => {}
            }
        });
        runtime.block_on(state.server.stop());
        return Ok(());
    }

    #[cfg(feature = "egui-ui")]
    {
        let start_minimized = cli.minimized || autostart::start_minimized_preference(&state);
        let options = UiOptions {
            start_minimized,
            screenshot: cli.screenshot,
        };
        let result = ui::run(state.clone(), options);
        runtime.block_on(state.server.stop());
        return result.map_err(|err| anyhow::anyhow!("{err}"));
    }

    // Without the egui feature this binary is gateway-only: wait for ctrl-c
    // rather than exiting, so `deeplane.exe` still does something useful.
    #[cfg(not(feature = "egui-ui"))]
    {
        let _ = &cli.minimized;
        let _ = &cli.screenshot;
        println!("  this build has no window; ctrl-c to stop");
        runtime.block_on(async {
            let _ = tokio::signal::ctrl_c().await;
        });
        runtime.block_on(state.server.stop());
        Ok(())
    }
}

/// Tracing setup. Interactive runs log to the console; a Windows service has
/// no console in Session 0, so its log goes to `logs\deeplane-service.log`
/// next to the exe (created on demand, appended across restarts).
fn init_tracing(service: bool) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "deeplane=info,tower_http=warn".into());
    let builder = tracing_subscriber::FmtSubscriber::builder()
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(false);
    if service {
        #[derive(Clone)]
        struct LogFile(std::sync::Arc<std::sync::Mutex<std::fs::File>>);
        impl std::io::Write for LogFile {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                match self.0.lock() {
                    Ok(mut file) => file.write(buf),
                    Err(_) => Ok(0),
                }
            }
            fn flush(&mut self) -> std::io::Result<()> {
                match self.0.lock() {
                    Ok(mut file) => std::io::Write::flush(&mut *file),
                    Err(_) => Ok(()),
                }
            }
        }
        let file = (|| -> Option<LogFile> {
            let exe = std::env::current_exe().ok()?;
            let dir = exe.parent()?.join("logs");
            std::fs::create_dir_all(&dir).ok()?;
            let path = dir.join("deeplane-service.log");
            if std::fs::metadata(&path).map(|m| m.len() > 5_000_000).unwrap_or(false) {
                let _ = std::fs::remove_file(&path);
            }
            let file = std::fs::OpenOptions::new().create(true).append(true).open(path).ok()?;
            Some(LogFile(std::sync::Arc::new(std::sync::Mutex::new(file))))
        })();
        match file {
            Some(file) => {
                let _ = builder.with_writer(move || file.clone()).try_init();
                return;
            }
            None => {
                let _ = builder.with_writer(std::io::stderr).try_init();
                return;
            }
        }
    }
    let _ = builder.try_init();
}

/// A GUI binary starts with no console. Only the flags that print get one, so
/// a background launch stays silent and `deeplane --probe` still works.
#[cfg(all(windows, not(debug_assertions)))]
fn allocate_console_if_needed() {
    // A service must never allocate a console in Session 0.
    if std::env::args().any(|arg| arg == "--service") {
        return;
    }
    let wants = std::env::args().skip(1).any(|arg| {
        matches!(
            arg.as_str(),
            "--probe"
                | "--print-config"
                | "--headless"
                | "--help"
                | "-h"
                | "--version"
                | "-V"
        )
    });
    if wants {
        extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
            fn AllocConsole() -> i32;
        }
        // Borrow the console that started us when there is one, so `deeplane
        // --probe` typed in a terminal prints there instead of opening a second
        // window. Only a launch with no parent console gets a fresh one.
        unsafe {
            if AttachConsole(u32::MAX) == 0 {
                AllocConsole();
            }
        }
    }
}

#[cfg(any(not(windows), debug_assertions))]
fn allocate_console_if_needed() {}

/// Keep the Theos balance fresh without the UI having to be open.
fn spawn_balance_refresh(state: Arc<AppState>) {
    tokio::spawn(async move {
        // First pass shortly after boot, then every ten minutes.
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        loop {
            let keys = state.store.list_keys().await.unwrap_or_default();
            for key in keys {
                let check = state.check_key(&key).await;
                tracing::info!(
                    label = %key.label,
                    status = check.status,
                    balance = check.balance.as_deref().unwrap_or("-"),
                    "key check"
                );
            }
            tokio::time::sleep(std::time::Duration::from_secs(600)).await;
        }
    });
}
