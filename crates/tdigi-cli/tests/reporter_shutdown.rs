#![cfg(unix)]

use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    net::TcpListener,
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[test]
fn receiver_failure_exits_even_when_the_reporting_terminal_stops_reading() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let dir = tempfile::tempdir()?;
    let profile = dir.path().join("receiver.yaml");
    fs::write(
        &profile,
        format!(
            "version: 1
swl: true
station: {{call: N1DQ, grid: FN42hn}}
source: {{type: web_sdr, url: 'ws://{}', rate: 12000, freq_hz: 14074000, opted_in: true}}
receive_plan:
  kind: explicit
  slices:
    - {{name: primary, mode: FT8, offset_hz: 0, decoder: jt9}}
",
            listener.local_addr()?
        ),
    )?;
    let (mut writer, reader) = UnixStream::pair()?;
    let watchdog = Duration::from_secs(10);
    reader.set_read_timeout(Some(watchdog))?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_tdigi"))
        .args(["m1", "live", "--config"])
        .arg(profile)
        .args(["--psk-reporter", "N1DQ", "FN42hn"])
        .stderr(Stdio::from(OwnedFd::from(writer.try_clone()?)))
        .spawn()?;

    listener.set_nonblocking(true)?;
    let start = Instant::now();
    let mut peer = loop {
        match listener.accept() {
            Ok((peer, _)) => break peer,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && start.elapsed() < watchdog => {
                assert!(child.try_wait()?.is_none(), "CLI exited before handshake");
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    };
    peer.set_read_timeout(Some(watchdog))?;
    let mut request = BufReader::new(&peer);
    loop {
        let mut line = String::new();
        assert_ne!(request.read_line(&mut line)?, 0);
        if line == "\r\n" {
            break;
        }
    }
    // The startup banner has been written. Stall stderr before the receiver
    // error so that a synchronous final write would never complete.
    writer.set_nonblocking(true)?;
    loop {
        match writer.write(b"x") {
            Ok(1) => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            other => panic!("could not fill stderr: {other:?}"),
        }
    }
    writer.set_nonblocking(false)?;
    peer.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
    drop(peer);
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            assert_eq!(status.code(), Some(1));
            return Ok(());
        }
        if start.elapsed() >= watchdog {
            let _ = child.kill();
            child.wait()?;
            panic!("CLI still waiting for its terminal");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn preview_checks_spotting_against_the_selected_modes_without_opening_a_receiver() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("site.yaml");
    let yaml = format!(
        "version: 1
swl: true
station: {{call: N1DQ, grid: FN42hn}}
source: {{type: web_sdr, url: 'ws://{}/private', rate: 12000, freq_hz: 14074000, opted_in: true}}
decode: {{hidden_modes: [FT8]}}
receive_plan:
  kind: explicit
  slices:
    - {{name: primary, mode: FT8, offset_hz: 0, decoder: jt9}}
    - {{name: morse, mode: CW, offset_hz: 0, decoder: cw}}
",
        listener.local_addr().unwrap()
    );
    fs::write(&profile, &yaml).unwrap();
    let preview = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tdigi"))
            .args(["m1", "live", "--show-plan", "--config"])
            .arg(&profile)
            .args(["--psk-reporter", "N1DQ", "FN42hn"])
            .args(extra)
            .output()
            .unwrap()
    };
    let rejected = preview(&[]);
    assert!(!rejected.status.success() && rejected.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("requires an enabled FT8 or FT4 slice"),
        "{rejected:?}"
    );
    let enabled = preview(&["--enable-mode", "ft8", "--disable-mode", "cw"]);
    assert!(
        enabled.status.success() && enabled.stderr.is_empty(),
        "{enabled:?}"
    );
    let text = String::from_utf8(enabled.stdout).unwrap();
    assert!(text.contains(" FT8 ") && !text.contains(" CW "), "{text}");
    for private in ["N1DQ", "FN42", "private", "127.0.0.1"] {
        assert!(!text.contains(private), "{text}");
    }
    assert_eq!(fs::read_to_string(profile).unwrap(), yaml);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}
