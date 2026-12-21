fn main() {
    // The page's calls of the app's own (src/uninstall.rs, src/memory.rs, src/logs.rs, src/update.rs, src/account.rs), which capabilities/main.json lets
    // Fren's page make.
    let manifest = tauri_build::AppManifest::new().commands(&[
        "uninstall",
        "forget_everything",
        "export_memory",
        "memory_done",
        "export_logs",
        "update",
        "download_update",
        "restart_to_update",
        "set_update_auto",
        "check_update",
        "install_update",
        "set_update_daily",
        "account",
        "send_code",
        "check_code",
        "sign_out",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("Tauri's build step runs");
}
