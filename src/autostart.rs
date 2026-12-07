//! Start-with-Windows, and whether the window should come up hidden.
//!
//! Lives outside the UI module so the Tauri shell can use it without pulling
//! egui into the build.
//!
//! Autostart is a per-user registry value, not a service: no elevation, no
//! admin surface, and disabling it is one `reg delete` the UI performs for you.

use std::process::Command;
use std::sync::Arc;

use crate::http::AppState;

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const VALUE: &str = "deeplane";

fn reg(args: &[&str]) -> Option<String> {
    let mut command = Command::new("reg");
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

pub fn enabled() -> bool {
    reg(&["query", RUN_KEY, "/v", VALUE])
        .map(|output| output.contains(VALUE))
        .unwrap_or(false)
}

pub fn set(enabled: bool) -> std::io::Result<()> {
    if enabled {
        let exe = std::env::current_exe()?;
        let command_line = format!("\"{}\" --minimized", exe.display());
        // `reg()` runs with CREATE_NO_WINDOW, so enabling autostart does not
        // flash a console at the user.
        match reg(&[
            "add",
            RUN_KEY,
            "/v",
            VALUE,
            "/t",
            "REG_SZ",
            "/d",
            &command_line,
            "/f",
        ]) {
            Some(_) => Ok(()),
            None => Err(std::io::Error::other("reg add failed")),
        }
    } else {
        // Removing a value that is not there is not a failure worth surfacing.
        let _ = reg(&["delete", RUN_KEY, "/v", VALUE, "/f"]);
        Ok(())
    }
}

pub fn start_minimized_preference(state: &Arc<AppState>) -> bool {
    state
        .ui_prefs
        .read()
        .map(|prefs| prefs.start_minimized)
        .unwrap_or(false)
}

pub fn set_start_minimized(state: &Arc<AppState>, value: bool) {
    if let Ok(mut prefs) = state.ui_prefs.write() {
        prefs.start_minimized = value;
        let snapshot = prefs.clone();
        drop(prefs);
        let store = state.store.clone();
        tokio::spawn(async move {
            if let Ok(text) = serde_json::to_string(&snapshot) {
                let _ = store.meta_set("ui_prefs", &text).await;
            }
        });
    }
}
