fn main() {
    // The page's one call of the app's own (src/uninstall.rs), which capabilities/main.json lets Fren's page make.
    let manifest = tauri_build::AppManifest::new().commands(&["uninstall"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("Tauri's build step runs");
}
