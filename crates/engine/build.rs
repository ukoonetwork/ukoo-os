// sherpa-onnx's build script sets the library path for itself only, so the engine binary gets it here.
fn main() {
    // With rerun-if lines, cargo reruns this only for them, so a change to this file needs its own.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SHERPA_ONNX_LIB_DIR");
    if let Ok(dir) = std::env::var("SHERPA_ONNX_LIB_DIR") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        // In the Linux packages, the program is usr/bin/ukoo and the libraries are in usr/lib/Ukoo.
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN/../lib/Ukoo");
        return;
    }
    // Installed, the libraries sit beside the program: ~/.ukoo/bin/ukoo and ~/.ukoo/lib.
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,@executable_path/../lib");
    // In the Ukoo app, the program is Contents/MacOS/ukoo and the libraries are in Contents/Frameworks.
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,@executable_path/../Frameworks");
}
