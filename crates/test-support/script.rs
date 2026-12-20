use std::{
    ffi::OsStr,
    fs,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::Path,
    process::Command,
};

pub fn write(path: &Path, contents: impl AsRef<[u8]>) {
    // A concurrent fork can inherit even a close-on-exec writer until exec,
    // causing ETXTBSY. Only the short-lived shell opens the script for writing.
    let status = Command::new("/bin/sh")
        .args(["-c", r#"printf '%s' "$2" > "$1""#, "write-test-script"])
        .arg(path)
        .arg(OsStr::from_bytes(contents.as_ref()))
        .status()
        .expect("start shell to write test script");
    assert!(
        status.success(),
        "writing {} failed: {status}",
        path.display()
    );
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}
