use std::{env, path::Path, process::Command};

// Soapy caches loaded modules process-wide. Set the test plugin directory on a
// child so concurrently running application tests cannot see the synthetic device.
pub fn run_isolated(dir: &Path, test_name: &str) {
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
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture", "--color", "never"])
        .env("TDIGI_TEST_SOAPY_DIR", dir)
        .env("SOAPY_SDR_ROOT", dir) // Isolate the test rtlsdr factory from installed hardware modules.
        // SoapySDR 0.8 treats paths ending in "so" as files, even without a dot.
        .env("SOAPY_SDR_PLUGIN_PATH", dir.join("."))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed; 0 failed"),
        "{test_name} failed or did not run in child:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
