fn main() {
    // The page's calls of the app's own (src/uninstall.rs, src/memory.rs), which capabilities/main.json lets Fren's page make.
    let manifest = tauri_build::AppManifest::new().commands(&["uninstall", "forget_everything", "export_memory", "memory_done"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("Tauri's build step runs");
}
