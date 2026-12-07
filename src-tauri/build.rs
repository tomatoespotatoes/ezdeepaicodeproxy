// The window is pointed at the gateway origin (http://127.0.0.1:port), which
// Tauri treats as a remote origin. Remote webviews get IPC, but every
// application command still has to be named in the app manifest and allowed by
// the capability, otherwise the call fails with "not allowed by ACL" before it
// reaches the handler.
fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(
            tauri_build::AppManifest::new().commands(&[
                "autostart_get",
                "autostart_set",
                "open_data_dir",
                "quit_app",
            ]),
        ),
    )
    .expect("failed to run tauri-build");
}
