//! DeepAI-Proxy desktop shell.
//!
//! The window is a WebView pointed at the gateway's own origin, so the control
//! room and the API share one address: no CORS, no serialisation layer, and the
//! exact same UI is available to a browser if you open the URL yourself.
//!
//! The gateway lives on its own runtime in a background thread. The event loop
//! here owns nothing but windows and the tray, which is what keeps the gateway
//! answering while the window is hidden.

// A window, not a console: launching this build must never open a black cmd
// box next to the app. Logs go to %LOCALAPPDATA%\DeepAI-Proxy\app.log.
#![windows_subsystem = "windows"]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use deeplane::autostart;
use deeplane::config::Config;
use deeplane::http::AppState;
use deeplane::keys;
use deeplane::lane::Lane;
use deeplane::store::Store;

/// What the commands need, handed to Tauri as managed state.
struct Shell {
    state: Arc<AppState>,
    data_dir: PathBuf,
}

fn main() {
    init_logging();

    tauri::Builder::default()
        .setup(|app| {
            let (shell, addr) = boot()?;
            let state = shell.state.clone();
            app.manage(shell);
            build_window(app.handle(), addr)?;
            build_tray(app.handle())?;
            spawn_balance_refresh(state);
            Ok(())
        })
        // Closing the window hides it; the tray's Quit is the only way out.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            autostart_get,
            autostart_set,
            open_data_dir,
            quit_app
        ])
        .run(tauri::generate_context!())
        .expect("the DeepAI-Proxy window failed to start");
}

/// Logs to a file, because there is no console to log to.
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
            Ok(mut file) => file.flush(),
            Err(_) => Ok(()),
        }
    }
}

fn init_logging() {
    let target = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|dir| dir.join("DeepAI-Proxy"));

    let file = target.as_ref().and_then(|dir| {
        std::fs::create_dir_all(dir).ok()?;
        let path = dir.join("app.log");
        // Keep one file, and start over once it grows past a couple of megabytes.
        if std::fs::metadata(&path).map(|m| m.len() > 2_000_000).unwrap_or(false) {
            let _ = std::fs::remove_file(&path);
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });

    let filter = std::env::var("RUST_LOG")
        .unwrap_or_else(|_| "deepai_proxy=info,deeplane=info".into());
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(false);

    match file {
        Some(file) => {
            let shared = std::sync::Arc::new(std::sync::Mutex::new(file));
            let _ = builder
                .with_writer(move || LogFile(shared.clone()))
                .try_init();
        }
        None => {
            let _ = builder.with_writer(std::io::stderr).try_init();
        }
    }
}

/// Start the gateway and keep its runtime alive for the life of the process.
fn boot() -> anyhow::Result<(Shell, SocketAddr)> {
    let (mut cfg, path, _overrides) = Config::load(None)?;
    adopt_data_dir(&mut cfg, path.as_deref())?;
    match &path {
        Some(path) => tracing::info!(config = %path.display(), "configuration file"),
        None => tracing::info!("configuration: defaults"),
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("deepai-proxy")
        .build()?;

    let state = runtime.block_on(async {
        let store = Store::open(cfg.store_path()).await?;
        for note in keys::bootstrap(&cfg, &store).await? {
            tracing::info!("{note}");
        }
        let lane = Lane::new(&cfg.lane, cfg.machine())?;
        let state = AppState::new(cfg.clone(), store, lane);
        state.load_runtime().await?;
        if let Err(err) = state.refresh_catalog().await {
            tracing::warn!(error = %err, "catalog unavailable at boot");
        }
        Ok::<_, anyhow::Error>(state)
    })?;

    // A taken port is the likeliest start-up failure on a machine that may be
    // running the old build too. Walk forward rather than refusing to open.
    let mut bound: Option<SocketAddr> = None;
    let mut last_error = None;
    for offset in 0..12u16 {
        let port = cfg.server.port.saturating_add(offset);
        match runtime.block_on(state.server.start(state.clone(), &cfg.server.host, port)) {
            Ok(addr) => {
                if offset > 0 {
                    tracing::warn!(port, "configured port was busy; using the next free one");
                }
                bound = Some(addr);
                break;
            }
            Err(err) => last_error = Some(err),
        }
    }
    let addr = match bound {
        Some(addr) => addr,
        None => {
            return Err(anyhow::anyhow!(
                "no free port: {}",
                last_error
                    .map(|err| err.to_string())
                    .unwrap_or_else(|| "unknown".into())
            ))
        }
    };

    // Park the runtime on its own thread. Dropping it here would tear down the
    // listener the window is about to talk to.
    std::thread::Builder::new()
        .name("deepai-proxy-keepalive".into())
        .spawn(move || {
            runtime.block_on(async { futures::future::pending::<()>().await });
        })?;

    let data_dir = cfg
        .store_path()
        .parent()
        .map(|path| path.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));

    Ok((Shell { state, data_dir }, addr))
}

/// Put the database somewhere a launched-from-anywhere app can find again.
///
/// A relative `data/deeplane.sqlite3` resolves against the working directory,
/// which for a shortcut, the Start menu and a tray autostart are three
/// different places. Unless the config file or DEEPLANE_DATA_DIR says
/// otherwise, the store lives in %LOCALAPPDATA%\DeepAI-Proxy, and a database
/// left in a legacy location is copied over once so no key or transcript is
/// lost in the move.
fn adopt_data_dir(cfg: &mut Config, config_path: Option<&std::path::Path>) -> anyhow::Result<()> {
    let overridden = std::env::var_os("DEEPLANE_DATA_DIR").is_some()
        || std::env::var_os("DEEPAI_DATA_DIR").is_some()
        || config_path.is_some();
    if overridden {
        tracing::info!(path = %cfg.store.path.display(), "store path from configuration");
        return Ok(());
    }

    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        tracing::warn!("LOCALAPPDATA is not set; keeping the relative store path");
        return Ok(());
    };
    let dir = PathBuf::from(local).join("DeepAI-Proxy");
    std::fs::create_dir_all(&dir)?;
    let target = dir.join("deepai-proxy.sqlite3");

    if !target.exists() {
        // Older builds resolved `data/` against the working directory, which
        // was the repository root, `src-tauri`, or `target/debug` depending on
        // how the app was started. Look in all of those and take the biggest
        // file: an empty shell of a database is a few kilobytes, a real one
        // with keys and transcripts is not.
        let mut legacy = [None, Some(".."), Some("../.."), Some("../../..")]
            .iter()
            .filter_map(|up| {
                let base = match up {
                    None => std::env::current_dir().ok()?,
                    Some(up) => std::env::current_dir().ok()?.join(up).canonicalize().ok()?,
                };
                Some(base.join("data").join("deeplane.sqlite3"))
            })
            .chain(
                std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(|p| p.join("data").join("deeplane.sqlite3"))),
            )
            .filter(|path| path.is_file())
            .collect::<Vec<_>>();
        legacy.sort_by_key(|path| std::fs::metadata(path).map(|m| m.len()).unwrap_or(0));
        if let Some(source) = legacy.pop() {
            match std::fs::copy(&source, &target) {
                Ok(bytes) => tracing::info!(
                    from = %source.display(),
                    to = %target.display(),
                    bytes,
                    "migrated an existing store"
                ),
                Err(err) => tracing::warn!(error = %err, "could not copy the legacy store"),
            }
        }
    }

    cfg.store.path = target;
    tracing::info!(path = %cfg.store.path.display(), "store path");
    Ok(())
}

fn build_window(app: &AppHandle, addr: SocketAddr) -> anyhow::Result<()> {
    let url: tauri::Url = format!("http://{addr}/").parse()?;
    // The registry Run entry passes --minimized so a login start goes straight
    // to the tray. Without this the window popped up on every sign-in.
    let start_minimized = std::env::args().skip(1).any(|arg| arg == "--minimized");
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title("DeepAI-Proxy")
        .inner_size(1280.0, 840.0)
        .min_inner_size(1000.0, 640.0)
        .visible(!start_minimized)
        .center()
        .build()?;

    // Second instance of the same click: focus instead of stacking windows.
    if !start_minimized {
        window.show()?;
        window.set_focus()?;
    }
    Ok(())
}

fn build_tray(app: &AppHandle) -> anyhow::Result<()> {
    let show = MenuItem::with_id(app, "show", "Open dashboard", true, None::<&str>)?;
    let copy = MenuItem::with_id(app, "copy", "Copy OpenAI base URL", true, None::<&str>)?;
    let refresh = MenuItem::with_id(app, "refresh", "Refresh catalog", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit DeepAI-Proxy", true, None::<&str>)?;
    let first = PredefinedMenuItem::separator(app)?;
    let second = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&show, &copy, &first, &refresh, &second, &quit])?;

    let mut builder = TrayIconBuilder::with_id("deepai-proxy")
        .tooltip("DeepAI-Proxy — gateway running")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => reveal(app),
            "copy" => copy_base_url(app),
            "refresh" => {
                if let Some(shell) = app.try_state::<Shell>() {
                    let state = shell.state.clone();
                    tauri::async_runtime::spawn(async move {
                        match state.refresh_catalog().await {
                            Ok(catalog) => tracing::info!(
                                models = catalog.cards.len(),
                                "catalog refreshed from tray"
                            ),
                            Err(err) => tracing::warn!(error = %err, "refresh failed"),
                        }
                    });
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                reveal(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

fn reveal(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn copy_base_url(app: &AppHandle) {
    let Some(shell) = app.try_state::<Shell>() else { return };
    let state = shell.state.clone();
    let Some(window) = app.get_webview_window("main") else { return };
    tauri::async_runtime::spawn(async move {
        let base = match state.server.addr().await {
            Some(addr) => format!("http://{addr}/v1"),
            None => return,
        };
        let script = format!(
            "navigator.clipboard.writeText({});",
            serde_json::to_string(&base).unwrap_or_else(|_| "\"\"".into())
        );
        let _ = window.eval(&script);
    });
}

fn spawn_balance_refresh(state: Arc<AppState>) {
    tauri::async_runtime::spawn(async move {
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

#[tauri::command]
fn autostart_get() -> bool {
    autostart::enabled()
}

#[tauri::command]
fn autostart_set(enabled: bool) -> Result<bool, String> {
    autostart::set(enabled).map_err(|err| err.to_string())?;
    Ok(autostart::enabled())
}

#[tauri::command]
fn open_data_dir(app: AppHandle) -> Result<bool, String> {
    let Some(shell) = app.try_state::<Shell>() else {
        return Err("the shell has not booted yet".into());
    };
    let path = shell.data_dir.clone();
    let mut command = std::process::Command::new("explorer");
    command.arg(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn().map_err(|err| err.to_string())?;
    Ok(true)
}

#[tauri::command]
fn quit_app(app: AppHandle) -> Result<bool, String> {
    app.exit(0);
    Ok(true)
}
