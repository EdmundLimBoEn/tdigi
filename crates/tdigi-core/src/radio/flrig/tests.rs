use super::*;
use crate::radio::interfaces::{PttControl, PttKind};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};

type Step = (&'static str, &'static str, &'static str);
const ONLINE: Step = ("get_xcvr", "", "<string>IC-705</string>");
const SIMPLEX: Step = ("get_split", "", "<i4>0</i4>");
const DIAL: Step = ("get_vfo", "", "<string>14074000</string>");
const USB: Step = ("get_mode", "", "<string>USB-D</string>");
const KEY: Step = ("set_ptt", "<int>1</int>", "<string></string>");
const RELEASE: Step = ("set_ptt", "<int>0</int>", "<string/>");
const OFF: Step = ("get_ptt", "", "<int>0</int>");
const ON: Step = ("get_ptt", "", "<int>1</int>");
const TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) fn server(steps: Vec<Step>) -> (SocketAddr, thread::JoinHandle<()>) {
    server_with(steps, |_| {})
}

fn server_with(
    steps: Vec<Step>,
    before_last_chunk: impl Fn(&str) + Send + 'static,
) -> (SocketAddr, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        for (method, arg, value) in steps {
            let (socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(TIMEOUT)).unwrap();
            let mut reader = BufReader::new(socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut headers).unwrap(), 0);
            }
            assert!(headers.starts_with("POST /RPC2 HTTP/1.1\r\n"));
            assert!(headers.contains("Content-Type: text/xml\r\n"));
            let length = headers
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut xml = vec![0; length];
            reader.read_exact(&mut xml).unwrap();
            let xml = String::from_utf8(xml).unwrap();
            let doc = roxmltree::Document::parse(&xml).unwrap();
            assert!(doc.root_element().has_tag_name("methodCall"));
            assert_eq!(
                doc.root_element()
                    .first_element_child()
                    .unwrap()
                    .text()
                    .unwrap(),
                format!("rig.{method}")
            );
            if arg.is_empty() {
                assert!(!xml.contains("<param>"));
            } else {
                assert!(
                    xml.contains(&format!("<param><value>{arg}</value></param>")),
                    "{xml}"
                );
            }
            let socket = reader.get_mut();
            if value == "stall" {
                thread::sleep(Duration::from_millis(300));
                continue;
            }
            if value.starts_with("HTTP/") {
                socket.write_all(value.as_bytes()).unwrap();
                continue;
            }
            let body = if value.starts_with("<fault>") {
                format!("<methodResponse>{value}</methodResponse>")
            } else {
                format!(
                    "<?xml version=\"1.0\"?>\r\n<methodResponse><params><param>\r\n<value>{value}</value>\r\n</param></params></methodResponse>\r\n"
                )
            };
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-length: {}\r\n\r\n",
                body.len()
            )
            .unwrap();
            let mut parts = body.as_bytes().chunks(37).peekable();
            while let Some(part) = parts.next() {
                if parts.peek().is_none() {
                    before_last_chunk(method);
                }
                socket.write_all(part).unwrap();
            }
        }
    });
    (address, handle)
}

#[test]
fn reads_state_and_confirms_typed_vfo_and_mode_writes() {
    let (address, handle) = server(vec![
        ONLINE,
        DIAL,
        USB,
        SIMPLEX,
        OFF,
        ONLINE,
        ("set_vfo", "<double>7074000</double>", "<string/>"),
        ("get_vfo", "", "<double>7074000.000</double>"),
        ONLINE,
        ("set_mode", "<string>LSB</string>", "<int>1</int>"),
        ("get_mode", "", "LSB"),
    ]);
    let mut rig = Flrig::new(address, TIMEOUT).unwrap();
    let state = rig.state().unwrap();
    assert_eq!(state.frequency_hz, 14_074_000);
    assert_eq!(state.mode, "USB-D");
    assert!(!state.split);
    assert_eq!(state.ptt, Some(false));
    let receiver = ReceiverId("current".into());
    rig.set_receiver_frequency(&receiver, 7_074_000).unwrap();
    rig.set_mode("LSB").unwrap();
    handle.join().unwrap();
}

#[test]
fn ptt_checks_dial_and_readback_and_invalidates_old_permits() {
    let (address, handle) = server(vec![ONLINE, SIMPLEX, DIAL, KEY, ON, RELEASE, OFF, ONLINE]);
    let ptt = FlrigPtt::for_dial(address, 14_074_000).unwrap();
    let foreign = FlrigPtt::for_dial(address, 14_074_000)
        .unwrap()
        .prepare_key()
        .unwrap();
    let control: &dyn PttControl = &ptt;
    assert_eq!(control.kind(), PttKind::Cat);
    let permit = control.prepare_key().unwrap();
    assert!(control.key(foreign, Instant::now() + TIMEOUT).is_err());
    control.key(permit, Instant::now() + TIMEOUT).unwrap();
    control.release(Instant::now() + TIMEOUT).unwrap();
    assert!(
        control
            .key(permit, Instant::now() + TIMEOUT)
            .unwrap_err()
            .to_string()
            .contains("superseded")
    );
    handle.join().unwrap();
}

#[test]
fn loss_during_dial_read_blocks_key_but_permits_release() {
    let cancel = crate::Cancel::new();
    let loss = cancel.clone();
    let (address, handle) = server_with(
        vec![ONLINE, SIMPLEX, DIAL, RELEASE, OFF, ONLINE],
        move |method| {
            if method == "get_vfo" {
                loss.cancel();
            }
        },
    );
    let ptt = FlrigPtt::for_dial(address, 14_074_000).unwrap();
    assert!(
        ptt.key_with_cancel(
            ptt.prepare_key().unwrap(),
            Instant::now() + TIMEOUT,
            &cancel
        )
        .is_err()
    );
    assert!(cancel.is_cancelled());
    ptt.release(Instant::now() + TIMEOUT).unwrap();
    handle.join().unwrap();
}

#[test]
fn key_fails_closed_and_release_bypasses_preflight() {
    for mut steps in [
        vec![("get_xcvr", "", "<string/>")],
        vec![ONLINE, ("get_split", "", "<int>1</int>")],
        vec![ONLINE, ("get_split", "", "<int>2</int>")],
        vec![ONLINE, SIMPLEX, ("get_vfo", "", "7074000")],
        vec![ONLINE, SIMPLEX, ("get_vfo", "", "14074000.5")],
        vec![ONLINE, SIMPLEX, ("get_vfo", "", "14074000 Hz")],
        vec![ONLINE, SIMPLEX, DIAL, KEY, OFF],
    ] {
        steps.extend([RELEASE, OFF, ONLINE]);
        let (address, handle) = server(steps);
        let ptt = FlrigPtt::for_dial(address, 14_074_000).unwrap();
        assert!(
            ptt.key(ptt.prepare_key().unwrap(), Instant::now() + TIMEOUT)
                .is_err()
        );
        ptt.release(Instant::now() + TIMEOUT).unwrap();
        handle.join().unwrap();
    }
}

#[test]
fn fault_malformed_xml_and_http_errors_are_distinct_from_success() {
    for (value, error) in [
        (
            "<fault><value><struct><member><name>faultCode</name><value><int>-1</int></value></member></struct></value></fault>",
            "rejected",
        ),
        ("<int>1</i4>", "Invalid"),
        ("<nil>0</nil>", "Invalid"),
        ("<int>1</int><int>0</int>", "Invalid"),
        ("HTTP/1.1 500 Error\r\nContent-Length: 0\r\n\r\n", "HTTP"),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 999999\r\n\r\n",
            "Invalid",
        ),
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc",
            "Invalid",
        ),
    ] {
        let (address, handle) = server(vec![("get_ptt", "", value)]);
        let rig = Flrig::new(address, TIMEOUT).unwrap();
        assert!(rig.ptt().unwrap_err().to_string().contains(error));
        handle.join().unwrap();
    }
}

#[test]
fn stalled_release_expires_and_revokes_permit() {
    let (address, handle) = server(vec![("set_ptt", "<int>0</int>", "stall")]);
    let ptt = FlrigPtt::for_dial(address, 14_074_000).unwrap();
    let permit = ptt.prepare_key().unwrap();
    let start = Instant::now();
    let error = ptt.release(start + Duration::from_millis(80)).unwrap_err();
    assert!(error.to_string().contains("timed out"));
    assert!(start.elapsed() < Duration::from_millis(280));
    assert!(
        ptt.key(permit, Instant::now() + TIMEOUT)
            .unwrap_err()
            .to_string()
            .contains("superseded")
    );
    handle.join().unwrap();
}

#[test]
fn rejects_unrepresentable_or_unsafe_requests_before_io() {
    let address = DEFAULT_ADDRESS.parse().unwrap();
    assert!(Flrig::new(address, Duration::ZERO).is_err());
    let mut rig = Flrig::new(address, TIMEOUT).unwrap();
    assert!(rig.set_mode("USB</string>").is_err());
    assert!(rig.set_frequency(1 << 53).is_err());
    assert!(rig.receiver_state(&ReceiverId("B".into())).is_err());
}

#[test]
fn write_acknowledgements_cannot_replace_readback() {
    let (address, handle) = server(vec![
        ONLINE,
        ("set_vfo", "<double>7074000</double>", "<string/>"),
        DIAL,
        ONLINE,
        ("set_mode", "<string>LSB</string>", "<int>1</int>"),
        USB,
        ONLINE,
        ("set_split", "<int>1</int>", "<string/>"),
        SIMPLEX,
        RELEASE,
        ON,
    ]);
    let mut rig = Flrig::new(address, TIMEOUT).unwrap();
    assert!(rig.set_frequency(7_074_000).is_err());
    assert!(rig.set_mode("LSB").is_err());
    assert!(rig.set_split(true).is_err());
    let ptt = FlrigPtt::for_dial(address, 14_074_000).unwrap();
    assert!(ptt.release(Instant::now() + TIMEOUT).is_err());
    handle.join().unwrap();
}
