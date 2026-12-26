use std::{path::Path, process::Command};

fn check(dir: &Path) -> Command {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_tdigi"));
    cli.args(["m1", "check-js8"])
        .env("PATH", dir)
        .env_remove("TDIGI_JS8")
        .env_remove("TDIGI_JS8_TEXT");
    cli
}

#[track_caller]
fn failure(cli: &mut Command, helper: &str, variable: &str) -> String {
    let output = cli.output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.starts_with("tdigi: "), "{error:?}");
    for expected in [helper, variable] {
        assert!(
            error.split([' ', '(', ')']).any(|word| word == expected),
            "{error:?}"
        );
    }
    assert!(
        !error.contains("jt9 executable") && !error.contains("jt9 at "),
        "{error:?}"
    );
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
fn missing_helpers_identify_the_role_and_escape_the_requested_path() {
    let dir = tempfile::tempdir().unwrap();
    let mut cli = check(dir.path());
    failure(&mut cli, "js8", "TDIGI_JS8");
    // A resolvable decoder alone is insufficient. Neither program should run.
    cli.env("TDIGI_JS8", env!("CARGO_BIN_EXE_tdigi"));
    failure(&mut cli, "tdigi-js8-text", "TDIGI_JS8_TEXT");
    cli.env("TDIGI_JS8_TEXT", dir.path().join("missing\n\x1b[31mtext"));
    let error = failure(&mut cli, "tdigi-js8-text", "TDIGI_JS8_TEXT");
    assert!(error.contains(r"missing\n\u{1b}[31mtext"), "{error}");
}

#[test]
fn check_rejects_source_and_replay_options() {
    let dir = tempfile::tempdir().unwrap();
    for option in ["--iq", "--source", "--config"] {
        let output = check(dir.path()).args([option, "unused"]).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains(option));
        assert!(output.stdout.is_empty());
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    const TEXT: &str = r#"case "$*" in
    --version) echo 'tdigi-js8-text 2.2.0 protocol 2' ;;
    '1 0 tYuMzodwMXfN') echo '{"checksum":0,"command":"","compound":"","cq":false,"extra":"","from":"","kind":4,"message":"HELLO WORLD THIS IS A ","to":""}' ;;
    *) exit 1 ;;
esac"#;
    const WAV: &str = r#"case "$1" in
    -h) echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats' ;;
    -8) for wav do :; done
        test -s "$wav"
        echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1   '
        echo '<DecodeFinished>   1' ;;
    *) exit 1 ;;
esac"#;

    fn script(path: &Path, body: &str) {
        // Only the child holds the writer, so concurrent test forks cannot cause ETXTBSY.
        let status = Command::new("/bin/sh")
            .args(["-c", r#"printf '%s' "$2" > "$1""#, "write-helper"])
            .arg(path)
            .arg(format!("#!/bin/sh\nset -eu\n{body}\n"))
            .status()
            .unwrap();
        assert!(status.success());
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn interrupting_each_check_removes_the_temporary_files() {
        for stage in ["--version", "-h", "-8", "1"] {
            let dir = tempfile::tempdir().unwrap();
            let tmp = dir.path().join("scratch");
            fs::create_dir(&tmp).unwrap();
            let stop = r#"if test "$1" = "$STAGE"; then
    kill -INT "$PPID"
    exec /bin/sleep 4
fi"#;
            script(
                &dir.path().join("tdigi-js8-text"),
                &format!("{stop}\n{TEXT}"),
            );
            script(&dir.path().join("js8"), &format!("{stop}\n{WAV}"));
            let output = check(dir.path())
                .env("STAGE", stage)
                .env("TMPDIR", &tmp)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(130), "{stage} {output:?}");
            assert!(output.stdout.is_empty() && output.stderr.is_empty());
            assert!(fs::read_dir(tmp).unwrap().next().is_none());
        }
    }

    #[test]
    fn closed_error_pipe_preserves_lookup_failure() {
        let dir = tempfile::tempdir().unwrap();
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let output = check(dir.path()).stderr(writer).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
    }

    #[track_caller]
    fn success(cli: &mut Command, decoder: &Path, text: &Path) {
        let output = cli.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let decoder = decoder.canonicalize().unwrap();
        let text = text.canonicalize().unwrap();
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!(
                "js8 (Normal reference frame): {decoder:?}\ntdigi-js8-text (version and reference frame): {text:?}\n"
            )
        );
    }

    #[test]
    fn checks_path_and_overrides_and_prints_only_the_resolved_helpers() {
        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("decoder");
        let text = dir.path().join("tdigi-js8-text");
        script(&decoder, WAV);
        script(&text, TEXT);
        symlink(&decoder, dir.path().join("js8")).unwrap();
        let mut cli = check(dir.path());
        success(&mut cli, &decoder, &text);

        let decoder = dir.path().join("custom\n\x1b[31m decoder");
        let text = dir.path().join("custom\rtext");
        script(&decoder, WAV);
        script(&text, TEXT);
        cli.env("TDIGI_JS8", &decoder).env("TDIGI_JS8_TEXT", &text);
        success(&mut cli, &decoder, &text);
    }

    #[test]
    fn an_unusable_override_does_not_fall_back_to_path() {
        let dir = tempfile::tempdir().unwrap();
        script(&dir.path().join("js8"), WAV);
        script(&dir.path().join("tdigi-js8-text"), TEXT);
        let blocked = dir.path().join("no-execute");
        fs::write(&blocked, b"").unwrap();
        let error = failure(
            check(dir.path()).env("TDIGI_JS8", blocked),
            "js8",
            "TDIGI_JS8",
        );
        assert!(error.contains("no-execute"), "{error}");
    }

    #[test]
    fn rejects_incompatible_protocol_help_and_reference_frames() {
        let dir = tempfile::tempdir().unwrap();
        let decoder = dir.path().join("js8");
        let text = dir.path().join("tdigi-js8-text");
        script(&decoder, WAV);
        script(&text, "echo 'tdigi-js8-text 2.2.0 protocol 1'");
        let mut cli = check(dir.path());
        let error = failure(&mut cli, "tdigi-js8-text", "TDIGI_JS8_TEXT");
        assert!(error.contains("2.2.0 protocol 2"), "{error}");

        script(&text, &TEXT.replace("HELLO", "WRONG"));
        let error = failure(&mut cli, "tdigi-js8-text", "TDIGI_JS8_TEXT");
        assert!(error.contains("reference-frame"), "{error}");

        script(&text, TEXT);
        for (from, to, reason) in [
            ("--syncStats", "", "incompatible JS8 WAV decoder"),
            ("tYuMzodwMXfN", "WRONGFRAME00", "reference-frame"),
            (
                "<DecodeFinished>   1",
                "<DecodeFinished>   0",
                "completion count mismatch",
            ),
        ] {
            script(&decoder, &WAV.replace(from, to));
            let error = failure(&mut cli, "js8", "TDIGI_JS8");
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    fn failed_process_diagnostics_escape_paths_and_helper_output() {
        let dir = tempfile::tempdir().unwrap();
        script(&dir.path().join("js8"), WAV);
        script(&dir.path().join("tdigi-js8-text"), TEXT);
        let bad = dir.path().join("bad\t\x1b[31mhelper");
        script(
            &bad,
            r#"printf 'failed\r\n\033[31mwarning\007' >&2
exit 23"#,
        );
        for (name, variable) in [("js8", "TDIGI_JS8"), ("tdigi-js8-text", "TDIGI_JS8_TEXT")] {
            let error = failure(check(dir.path()).env(variable, &bad), name, variable);
            assert!(error.contains(r"bad\t\u{1b}[31mhelper"), "{error}");
            assert!(error.contains("exit status: 23"), "{error}");
            assert!(
                error.contains(r"failed\r\n\u{1b}[31mwarning\u{7}"),
                "{error}"
            );
        }
    }
}
