use std::{env, path::Path};

mod plugin {
    include!("plugin.rs");
}

// Soapy caches loaded modules process-wide. Set the test plugin directory on a
// child so concurrently running application tests cannot see the synthetic device.
pub fn run_isolated(dir: &Path, test_name: &str) {
    plugin::build(dir);
    let output = plugin::command(dir, env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture", "--color", "never"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed; 0 failed"),
        "{test_name} failed or did not run in child:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
