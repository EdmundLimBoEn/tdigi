use std::process::Command;

#[test]
fn port_listing_is_standalone_and_does_not_start_capture() {
    let live = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tdigi"));
        cmd.args(["m1", "live"]);
        cmd
    };
    let listing = live().arg("--list-serial-ports").output().unwrap();
    assert!(
        listing.status.success(),
        "{}",
        String::from_utf8_lossy(&listing.stderr)
    );
    assert!(listing.stderr.is_empty());
    let stdout = String::from_utf8(listing.stdout).unwrap();
    let mut seen = std::collections::HashSet::new();
    for port in stdout.lines() {
        assert!(seen.insert(port));
        assert!(
            port.starts_with("/dev/") || port.starts_with("COM"),
            "{port}"
        );
        assert!(!port.chars().any(char::is_control));
    }

    for args in [
        ["--config", "missing.yaml"],
        ["--source", "rtl_tcp"],
        ["--jt9", "missing-decoder"],
        ["--rate", "240000"],
    ] {
        let result = live()
            .arg("--list-serial-ports")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(error.contains("cannot be used with"), "{error}");
    }
}
