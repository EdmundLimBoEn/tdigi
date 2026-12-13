fn main() {
    tauri_build::build();
    // The macOS app links Homebrew's libSoapySDR weakly so it still opens on a
    // Mac that has no SoapySDR. Every use is guarded by soapy::runtime_available().
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos")
        && std::env::var_os("CARGO_FEATURE_SOAPY").is_some()
    {
        println!("cargo:rustc-link-arg-bins=-Wl,-weak-lSoapySDR");
    }
}
