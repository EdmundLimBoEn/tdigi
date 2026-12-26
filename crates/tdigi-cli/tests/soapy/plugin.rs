use std::{env, ffi::OsStr, path::Path, process::Command};

pub fn command(dir: &Path, program: impl AsRef<OsStr>) -> Command {
    let mut child = Command::new(program);
    // SoapySDR 0.8 treats paths ending in "so" as files, even without a dot.
    let plugins =
        env::join_paths([dir.join(".")]).expect("fixture directory must be a single plugin path");
    child
        .env("TDIGI_TEST_SOAPY_DIR", dir)
        .env("SOAPY_SDR_ROOT", dir)
        .env("SOAPY_SDR_PLUGIN_PATH", plugins);
    child
}

#[cfg(all(feature = "soapy", any(target_os = "linux", target_os = "macos")))]
pub fn build(dir: &Path) {
    let module = dir.join("fixtureSupport.so");
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tdigi-cli/tests/soapy/fixture.cpp");
    let status = Command::new("sh")
        .args([
            "-ec",
            r#"c++ -std=c++17 -O2 -Wall -Werror -fPIC -shared "$1" -o "$2" $(pkg-config --cflags --libs SoapySDR)"#,
            "build-soapy-fixture",
        ])
        .arg(fixture)
        .arg(module)
        .status()
        .unwrap();
    assert!(
        status.success(),
        "compile test module against the native SoapySDR SDK"
    );
}
