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
        .args([
            "-c",
            r#"umask 077 && printf '%s' "$2" > "$1""#,
            "write-test-script",
        ])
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

#[test]
fn parallel_scripts_run_verbatim_after_creation_and_replacement() {
    let dir = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        for name in ["decoder with spaces", "helper '$1' %s"] {
            let path = dir.path().join(name);
            scope.spawn(move || {
                let body = r#"#!/bin/sh
printf '%s\n' "$1""#;
                write(&path, body);
                let output = Command::new(&path).arg(name).output().unwrap();
                assert!(output.status.success());
                assert_eq!(output.stdout, format!("{name}\n").as_bytes());
                assert_eq!(fs::read(&path).unwrap(), body.as_bytes());
                assert_eq!(
                    fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                    0o700
                );

                write(&path, "#!/bin/sh\nexit 17\n");
                assert_eq!(Command::new(&path).status().unwrap().code(), Some(17));
            });
        }
    });
}
