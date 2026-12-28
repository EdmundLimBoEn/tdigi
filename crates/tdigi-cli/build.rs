fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc")
        && std::env::var_os("CARGO_FEATURE_SOAPY").is_some()
    {
        println!("cargo:rustc-link-arg=/DELAYLOAD:SoapySDR.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }
}
