use super::{Arc, Cat, Dial, Duration, Instant, Model, Result, Settings, Transport};
use Model::*;
mod g90;
use std::{collections::VecDeque, sync::Mutex};

#[derive(Default)]
struct Peer {
    responses: VecDeque<u8>,
    writes: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl super::PttTransport for Peer {
    fn set_line(&mut self, _: super::PttKind, _: bool) -> Result<()> {
        panic!("unexpected serial keying")
    }
}

impl Transport for Peer {
    fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
        crate::radio::icom::simulated_idle_clock(start)
    }
    fn write_frame(&mut self, b: &[u8], _: Instant) -> Result<()> {
        self.writes.lock().unwrap().push(b.to_vec());
        Ok(())
    }
    fn read_byte(&mut self, _: Instant) -> Result<Option<u8>> {
        self.responses
            .pop_front()
            .map(Some)
            .ok_or_else(|| "serial peer disconnected".into())
    }
}
impl Peer {
    fn reply(&mut self, address: u8, body: &[u8]) {
        self.responses.extend([0xfe, 0xfe, 0xe0, address]);
        self.responses.extend(body);
        self.responses.push_back(0xfd);
    }
}

fn preset(model: Model) -> Settings {
    Settings {
        model,
        port: "serial".into(),
        baud: None,
        address: None,
    }
}

#[test]
fn text_radios_use_their_own_frequency_width_and_data_modes() {
    for (model, wire, expected, lower) in [
        (Ftdx10, "FA014074000;MD0C;", "FA;MD0;", false),
        (Ftdx101, "FA014074000;MD08;", "FA;MD0;", true),
        (Ft710, "FA014074000;MD01;", "FA;MD0;", true),
        (Ts890s, "FA00014074000;OM0D;", "FA;OM0;", false),
        (Ts990s, "FA00014074000;OM0K;", "FA;OM0;", true),
        (K4, "FA00014074000;MD9;DT0;", "FA;MD;DT;", true),
        (Kx3, "FA00014074000;MD6;DT0;", "FA;MD;DT;", false),
    ] {
        let peer = Peer {
            responses: wire.bytes().collect(),
            ..Peer::default()
        };
        let writes = peer.writes.clone();
        let mut cat = Cat::new(&preset(model), peer).unwrap();
        assert_eq!(
            cat.poll().unwrap(),
            Some(Dial {
                hz: 14_074_000,
                lower
            })
        );
        assert_eq!(writes.lock().unwrap().concat(), expected.as_bytes());
        assert!(cat.provider().is_none());
    }
}

#[test]
fn reject_short_long_nondecimal_negative_stale_and_truncated_replies() {
    for data in [
        "FA014074000;",
        "FA00014074000",
        "FA0001407400X;",
        "FA-0014074000;",
        "FA00000000000;MD2;",
        "FB00014074000;",
        "?;",
        "FA00014074000;MD6;DT2;",
        "FA00014074000;MD4;",
        "FA0000000000000000000000000000;",
    ] {
        let mut cat = Cat::new(
            &preset(Kx3),
            Peer {
                responses: data.bytes().collect(),
                ..Peer::default()
            },
        )
        .unwrap();
        assert!(cat.poll().is_err(), "{data}");
    }
}

#[cfg(unix)]
#[test]
fn stop_during_serial_setup_interrupts_text_and_civ_queries() {
    use serialport::SerialPort;
    use std::io::{Read, Write};
    for (model, command) in [
        (Kx3, b"FA;".as_slice()),
        (Ic705, &[0xfe, 0xfe, 0xa4, 0xe0, 0x19, 0, 0xfd]),
    ] {
        let (mut master, mut slave) = serialport::TTYPort::pair().unwrap();
        slave.set_exclusive(false).unwrap();
        master.set_timeout(Duration::from_secs(3)).unwrap();
        let mut settings = preset(model);
        settings.port = slave.name().unwrap();
        let stop = crate::Cancel::new();
        let opening = Arc::new(stop.clone());
        let peer = std::thread::spawn(move || {
            let mut request = vec![0; command.len()];
            master.read_exact(&mut request).unwrap();
            assert_eq!(request, command);
            master.write_all(&command[..1]).unwrap();
            stop.cancel();
            master
        });
        let result = settings.connect(&opening).and_then(|mut cat| cat.poll());
        let _master = peer.join().unwrap();
        assert!(result.unwrap_err().is::<crate::Cancelled>());
    }
}

#[cfg(unix)]
#[test]
fn kx3_serial_reads_fragmented_frames_and_detects_disconnect() {
    use serialport::SerialPort;
    use std::io::{Read, Write};
    let (mut master, mut slave) = serialport::TTYPort::pair().unwrap();
    slave.set_exclusive(false).unwrap();
    master.set_timeout(Duration::from_secs(3)).unwrap();
    let mut settings = preset(Kx3);
    settings.port = slave.name().unwrap();
    let stop = crate::Cancel::new();
    let opening = Arc::new(stop.clone());
    let mut cat = settings.connect(&opening).unwrap();
    drop(opening);
    stop.cancel();
    let peer = std::thread::spawn(move || {
        for (command, reply) in [(b"FA;", "FA00007074000;"), (b"MD;", "MD2;"), (b"FA;", "")] {
            let mut bytes = [0; 3];
            master.read_exact(&mut bytes).unwrap();
            assert_eq!(&bytes, command);
            for byte in reply.bytes() {
                master.write_all(&[byte]).unwrap()
            }
        }
    });
    assert_eq!(cat.poll().unwrap().unwrap().hz, 7_074_000);
    assert!(cat.poll().is_err());
    peer.join().unwrap();
}

#[test]
fn icom_models_verify_identity_and_decode_bcd_including_ten_ghz() {
    for (model, id) in [
        (Ic7300, 0x94),
        (Ic7610, 0x98),
        (Ic9700, 0xa2),
        (Ic905, 0xac),
    ] {
        let mut peer = Peer::default();
        peer.reply(id, &[0x19, 0, id]);
        let (reply, hz): (&[u8], i64) = match model {
            Ic905 => (&[3, 0, 0, 0x20, 0x36, 0x04, 1], 10_436_200_000),
            Ic9700 => (&[3, 0, 0, 0x17, 0x44, 1], 144_170_000),
            _ => (&[3, 0, 0x40, 7, 0x14, 0], 14_074_000),
        };
        peer.reply(id, reply);
        peer.reply(id, &[4, 0, 3]);
        let writes = peer.writes.clone();
        let mut cat = Cat::new(&preset(model), peer).unwrap();
        assert_eq!(cat.poll().unwrap(), Some(Dial { hz, lower: true }));
        assert_eq!(
            writes.lock().unwrap()[0],
            [0xfe, 0xfe, id, 0xe0, 0x19, 0, 0xfd]
        );
        assert!(cat.provider().is_none());
    }
    let mut peer = Peer::default();
    peer.reply(0x94, &[0x19, 0, 0x98]);
    assert!(Cat::new(&preset(Ic7300), peer).is_err());
}

fn portable(split: u8) -> Peer {
    let mut peer = Peer::default();
    for body in [
        &[0x19, 0, 0xa4][..],
        &[0x26, 0, 1, 1, 2],
        &[0x25, 0, 0, 0x40, 7, 0x14, 0],
        &[0x1c, 0, 0],
        &[0x1a, 5, 0, 0x43, 1],
        &[0x1a, 5, 1, 0x19, 1],
        &[0x26, 0, 1, 1, 2],
        &[0x0f, split],
        &[0x1c, 0, 0],
        &[3, 0, 0x40, 7, 0x14, 0],
    ] {
        peer.reply(0xa4, body)
    }
    peer
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

#[test]
fn portable_ptt_excludes_polling_and_invalidates_permits_on_release() {
    let mut peer = portable(0);
    for body in [&[0xfb][..], &[0xfb], &[0x1c, 0, 0]] {
        peer.reply(0xa4, body)
    }
    let writes = peer.writes.clone();
    let mut cat = Cat::new(&preset(Ic705), peer).unwrap();
    let dial = cat.poll().unwrap().unwrap();
    assert_eq!(dial.hz, 14_074_000);
    let provider = cat.provider().unwrap();
    let ptt = provider.acquire_for_dial(14_074_000).unwrap();
    assert!(provider.acquire_for_dial(14_074_000).is_err());
    assert_eq!(cat.poll().unwrap(), None);
    let permit = ptt.prepare_key().unwrap();
    ptt.key(permit, deadline()).unwrap();
    ptt.release(deadline()).unwrap();
    assert!(ptt.key(permit, deadline()).is_err());
    let commands = writes.lock().unwrap();
    assert_eq!(commands[10], [0xfe, 0xfe, 0xa4, 0xe0, 0x1c, 0, 1, 0xfd]);
    assert_eq!(commands[11], [0xfe, 0xfe, 0xa4, 0xe0, 0x1c, 0, 0, 0xfd]);
    assert_eq!(commands[12], [0xfe, 0xfe, 0xa4, 0xe0, 0x1c, 0, 0xfd]);
}

#[test]
fn split_changed_dial_and_expired_deadline_cannot_key() {
    for (split, dial, expired) in [
        (1, 14_074_000, false),
        (0, 7_074_000, false),
        (0, 14_074_000, true),
    ] {
        let peer = portable(split);
        let writes = peer.writes.clone();
        let mut cat = Cat::new(&preset(Ic705), peer).unwrap();
        cat.poll().unwrap();
        let ptt = cat.provider().unwrap().acquire_for_dial(dial).unwrap();
        assert!(
            ptt.key(
                ptt.prepare_key().unwrap(),
                if expired { Instant::now() } else { deadline() }
            )
            .is_err()
        );
        assert!(
            !writes
                .lock()
                .unwrap()
                .iter()
                .any(|b| b[4..] == [0x1c, 0, 1, 0xfd])
        );
    }
}

#[test]
fn lost_key_ack_still_sends_off_and_blocks_reacquisition() {
    let mut peer = portable(0);
    peer.reply(0xa4, &[0xfb, 1]);
    let writes = peer.writes.clone();
    let mut cat = Cat::new(&preset(Ic705), peer).unwrap();
    cat.poll().unwrap();
    let provider = cat.provider().unwrap();
    let ptt = provider.acquire_for_dial(14_074_000).unwrap();
    assert!(ptt.key(ptt.prepare_key().unwrap(), deadline()).is_err());
    assert!(ptt.release(deadline()).is_err());
    drop(ptt);
    assert_eq!(
        writes.lock().unwrap().last().unwrap()[4..],
        [0x1c, 0, 0, 0xfd]
    );
    assert!(provider.acquire_for_dial(14_074_000).is_err());
}

#[test]
fn silent_ascii_peer_times_out_without_sending_another_query() {
    struct Silent(usize);
    impl Transport for Silent {
        fn write_frame(&mut self, bytes: &[u8], _: Instant) -> Result<()> {
            self.0 += 1;
            assert_eq!(bytes, b"FA;");
            Ok(())
        }
        fn read_byte(&mut self, deadline: Instant) -> Result<Option<u8>> {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
            Ok(None)
        }
    }
    let mut port = Silent(0);
    assert!(
        super::ascii(K4, &mut port)
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    assert_eq!(port.0, 1);
}

#[test]
fn disabled_timer_mic_input_and_voice_mode_each_block_keying() {
    for pattern in [
        &[0x1a, 5, 0, 0x43, 1][..],
        &[0x1a, 5, 1, 0x19, 1],
        &[0x26, 0, 1, 1, 2],
    ] {
        let mut peer = portable(0);
        let data = peer.responses.make_contiguous();
        let pos = data
            .windows(pattern.len())
            .rposition(|bytes| bytes == pattern)
            .unwrap();
        data[pos + if pattern[0] == 0x26 { 3 } else { 4 }] = 0;
        let writes = peer.writes.clone();
        let mut cat = Cat::new(&preset(Ic705), peer).unwrap();
        cat.poll().unwrap();
        let ptt = cat
            .provider()
            .unwrap()
            .acquire_for_dial(14_074_000)
            .unwrap();
        assert!(ptt.key(ptt.prepare_key().unwrap(), deadline()).is_err());
        assert!(
            writes
                .lock()
                .unwrap()
                .iter()
                .all(|b| b[4..] != [0x1c, 0, 1, 0xfd])
        );
    }
}
