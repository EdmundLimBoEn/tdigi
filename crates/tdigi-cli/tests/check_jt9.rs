use std::{path::Path, process::Command};

fn check() -> Command {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    cli.args(["m1", "check-jt9"]);
    cli
}

#[track_caller]
fn assert_launch(cli: &mut Command, executable: &Path) {
    let output = cli.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let path = executable.canonicalize().unwrap();
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("jt9 --help succeeded for {path:?}\n")
    );
}

#[track_caller]
fn failure(cli: &mut Command) -> String {
    let output = cli.output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        !error
            .strip_suffix('\n')
            .unwrap()
            .chars()
            .any(char::is_control),
        "{error:?}"
    );
    error
}

#[test]
fn missing_jt9_escapes_terminal_controls() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing\n\x1b[31mjt9");
    let error = failure(check().arg("--jt9").arg(missing));
    assert!(error.contains(r"missing\n\u{1b}[31mjt9"), "{error}");
    assert!(error.contains("was not found"), "{error}");
}

#[test]
fn check_rejects_receiver_and_replay_options() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    for args in [
        ["--source", "rtl_tcp"],
        ["--iq", "input"],
        ["--config", "profile"],
    ] {
        let output = check()
            .arg("--jt9")
            .arg(&missing)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains(args[0]));
        assert!(output.stdout.is_empty(), "{output:?}");
    }
}

#[cfg(windows)]
#[test]
fn checks_a_windows_executable_without_iq_or_a_receiver() {
    let exe = Path::new(env!("CARGO_BIN_EXE_tdigi"));
    assert_launch(check().arg("--jt9").arg(exe), exe);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{
        env, fs,
        os::unix::fs::{PermissionsExt, symlink},
        path::PathBuf,
    };

    fn stub(dir: &Path, status: u8) -> PathBuf {
        script(dir, &format!("exit {status}"))
    }

    fn script(dir: &Path, body: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let path = dir.join("jt9");
        // Keep the writable descriptor out of concurrent test forks (ETXTBSY).
        let writer = Command::new("/bin/sh")
            .args(["-c", r#"printf '%s' "$2" > "$1""#, "write-stub"])
            .arg(&path)
            .arg(format!(
                r#"#!/bin/sh
printf '%s\n' "$#" "$@" >> "$0.args"
echo "child stdout"
echo "child stderr" >&2
{body}
"#
            ))
            .status()
            .unwrap();
        assert!(writer.success());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    #[test]
    fn interrupting_help_removes_the_work_directory() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().join("scratch");
        fs::create_dir(&tmp).unwrap();
        let helper = script(
            dir.path(),
            r#"kill -INT "$PPID" || exit 23
exec /bin/sleep 4"#,
        );
        let output = check()
            .arg("--jt9")
            .arg(&helper)
            .env("TMPDIR", &tmp)
            .output()
            .unwrap();
        assert_help_only(&helper);
        assert_eq!(output.status.code(), Some(130), "{output:?}");
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
        assert!(fs::read_dir(tmp).unwrap().next().is_none());
    }

    #[test]
    fn closed_error_pipe_preserves_lookup_failure() {
        let dir = tempfile::tempdir().unwrap();
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let output = check()
            .arg("--jt9")
            .arg(dir.path().join("missing"))
            .stderr(writer)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
    }

    fn assert_help_only(path: &Path) {
        assert_eq!(
            fs::read_to_string(path.with_extension("args")).unwrap(),
            "1\n--help\n"
        );
    }

    #[test]
    fn explicit_jt9_runs_only_help_and_prints_the_escaped_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = stub(&dir.path().join("with spaces\n\x1b[31m"), 0);
        symlink(&target, dir.path().join("decoder")).unwrap();
        assert_launch(
            check()
                .current_dir(dir.path())
                .env("PATH", dir.path())
                .args(["--jt9", "./decoder"]),
            &target,
        );
        assert_help_only(&target);
    }

    #[test]
    fn default_jt9_skips_non_executable_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("jt9"), b"not executable").unwrap();
        let bin = dir.path().join("bin");
        let target = stub(&bin, 0);
        let path = env::join_paths([dir.path(), &bin]).unwrap();
        assert_launch(check().env("PATH", path), &target);
        assert_help_only(&target);
    }

    #[test]
    fn failed_help_does_not_try_a_later_path_entry() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first\r\x1b[31m");
        let later = dir.path().join("later");
        let bad = stub(&first, 23);
        let good = stub(&later, 0);
        let path = env::join_paths([first, later]).unwrap();
        let error = failure(check().env("PATH", path));
        assert!(error.contains(r"first\r\u{1b}[31m"), "{error}");
        assert!(error.contains("jt9 launch probe exited with"), "{error}");
        assert!(error.ends_with("23\n"), "{error}");
        assert!(!error.contains("child stderr"), "{error}");
        assert_help_only(&bad);
        assert!(!good.with_extension("args").exists());
    }
}
