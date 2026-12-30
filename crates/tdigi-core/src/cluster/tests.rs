use super::*;
use crate::{
    Cancel,
    awards::{AwardStore, Qso},
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

fn spot(line: &str) -> Spot {
    let Some(Message::Spot(spot)) = parse(line) else {
        panic!("expected a DX spot for {line}")
    };
    spot
}

#[test]
fn spider_and_cc_variations() {
    let s =
        spot("DX de W3LPL:     14027.5  3B8/G4BUO   Heard in PA and MD    2359Z FM19\x07\x07\r\n");
    assert_eq!(
        (
            s.spotter.as_str(),
            s.call.as_str(),
            s.frequency_hz,
            s.utc.as_str()
        ),
        ("W3LPL", "3B8/G4BUO", 14_027_500, "23:59Z")
    );
    assert_eq!(s.comment, "Heard in PA and MD");
    assert_eq!(s.locator.as_deref(), Some("FM19"));
    assert_eq!(s.band, Some("20m"));
    assert_eq!(s.mode, None);
    let s = spot("DX de VE7CC-1:144174.0  JA1ABC    FT8 -11 dB   0000Z");
    assert_eq!(
        (s.frequency_hz, s.mode, s.locator),
        (144_174_000, Some("FT8"), None)
    );
    assert_eq!(
        spot("dx DE N4ZR-# :  7025.125   VK2ABC  CW 23 dB 30 WPM CQ 0123z QF56AA")
            .locator
            .as_deref(),
        Some("QF56aa")
    );
    assert_eq!(spot("DX de K1TTT  28450 ZS6ABC 1030Z").comment, "");
    let s = spot("  21074.0   VU2ABC  30-Dec-2026 1153Z   FT8 LP    <9V1ABC>");
    assert_eq!(
        (s.frequency_hz, s.spotter.as_str(), s.comment.as_str()),
        (21_074_000, "9V1ABC", "FT8 LP")
    );
}

#[test]
fn bulletins_and_noise() {
    for service in ["WWV", "WCY"] {
        assert_eq!(
            parse(&format!("{service} de DK0WCY <12> : K=2 A=6 SFI=151")),
            Some(Message::Propagation {
                service: service.into(),
                station: "DK0WCY".into(),
                report: "<12> : K=2 A=6 SFI=151".into()
            })
        );
    }
    for line in [
        "",
        "login:",
        "9V1SWL de 9V1DX-2 30-Dec-2026 1145Z >",
        "To ALL de N0CALL: hi",
        "DX de W1AW: 14074.0 K1ABC 2360Z",
        "DX de K1TTT: NaN JA1ABC 1200Z",
        "DX de K1TTT: 0 JA1ABC 1200Z",
        "DX de K1TTT: 14074.0 JA1ABC FT8",
        "DX de W1AW: 7050.0 X 1200Z",
        "DX de K1TTT: 14074.0 JA1ABC 1300Z junk",
    ] {
        assert!(parse(line).is_none(), "{line}");
    }
    assert!(Login::new(SARTS, "9V1SWL\r\nDX 14074 K1ABC", true).is_err());
}

#[test]
fn award_priority_and_unknown_mode() {
    let countries = CountryFile::bundled();
    let mut store = AwardStore::default();
    store
        .merge([Qso {
            call: "JA1ABC".into(),
            date: "20261201".into(),
            time: "030000".into(),
            band: "20m".into(),
            mode: "FT8".into(),
            dxcc: Some(339),
            confirmed: false,
            state: None,
            cq_zone: None,
            grid: None,
        }])
        .unwrap();
    let index = store.index();
    for (freq, call, mode, credit) in [
        ("14074", "JA2XYZ", "FT8", Credit::Worked),
        ("14074", "JA2XYZ", "CQ", Credit::Worked),
        ("14030", "JA2XYZ", "CW", Credit::NewMode),
        ("7074", "JA2XYZ", "FT8", Credit::NewBand),
        ("7074", "VK2ABC", "FT8", Credit::Needed),
    ] {
        let s = spot(&format!("DX de 9V1ABC: {freq} {call} {mode} 1200Z"));
        assert_eq!(s.report(&countries, Some(&index), "OJ11").credit, credit);
    }
}

#[test]
fn reconnect_is_read_only() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let login = Login::new(&listener.local_addr().unwrap().to_string(), "9v1swl", true).unwrap();
    let cancel = Cancel::new();
    let stop = cancel.clone();
    let worker = thread::spawn(move || {
        let mut spots = vec![];
        login.run(&stop, |event| {
            if let Event::Message(Message::Spot(s)) = event {
                spots.push(s.call);
                if spots.len() == 2 {
                    stop.cancel();
                }
            }
        });
        spots
    });
    listener.set_nonblocking(true).unwrap();
    for call in ["K1ABC", "VK2ABC"] {
        let start = std::time::Instant::now();
        let (mut stream, _) = loop {
            match listener.accept() {
                Ok(pair) => break pair,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && start.elapsed() < Duration::from_secs(8) =>
                {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(e) => {
                    cancel.cancel();
                    panic!("missing cluster connection: {e}")
                }
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream.write_all(b"Welcome\r\n\xff\xfb\x01lo").unwrap();
        stream.write_all(b"gin: ").unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut text = String::new();
        reader.read_line(&mut text).unwrap();
        assert_eq!(text, "9V1SWL\r\n");
        stream
            .write_all(b"Welcome to DXSpider\r\n9V1SWL de DXNODE >")
            .unwrap();
        reader.read_line(&mut text).unwrap();
        assert_eq!(text, "9V1SWL\r\nsh/dx 30\r\n");
        writeln!(stream,"login: \r\nTo ALL de W1AW: hello\r\n9V1SWL de DXNODE >DX de W1AW: 14074.0 {call} FT8 IO91<>JO20 1200Z").unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut extra = vec![];
        reader.read_to_end(&mut extra).unwrap();
        assert!(extra.is_empty(), "{extra:?}");
    }
    assert_eq!(worker.join().unwrap(), ["K1ABC", "VK2ABC"]);
}

#[test]
fn imported_receivers_cannot_opt_in_and_my_call_is_required() {
    use crate::settings::Settings;
    let mut settings = Settings::default();
    assert!(!settings.cluster.enabled);
    settings.cluster.enabled = true;
    assert!(
        settings
            .normalize_validate()
            .unwrap_err()
            .to_string()
            .contains("My Call")
    );
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        file.path(),
        "version: 1\nswl: true\nstation:\n  call: 9v1swl\ncluster:\n  enabled: true\n",
    )
    .unwrap();
    let owned = Settings::load(file.path(), true).unwrap();
    assert_eq!(
        owned.cluster.login(&owned.station.call).unwrap(),
        Login::new("dxc.sarts.dcs1.biz:7300", "9V1SWL", false).unwrap()
    );
    assert!(!Settings::load(file.path(), false).unwrap().cluster.enabled);
}

#[test]
fn recent_spots_evict_the_oldest() {
    let mut recent = Recent::default();
    for n in 0..305 {
        recent.push(spot(&format!("DX de F1HDE: 10138.0 ZL3BWE FT8 {n} 0643Z")));
    }
    assert_eq!(recent.iter().count(), 300);
    assert_eq!(recent.iter().next().unwrap().comment, "FT8 304");
    assert_eq!(recent.iter().last().unwrap().comment, "FT8 5");
}
