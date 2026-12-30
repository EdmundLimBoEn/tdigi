use super::*;
use crate::radio::{
    g90::G90,
    ic7760::PttTransport,
    interfaces::{DataMode, PttKind, ReceiverControl, ReceiverId},
};

const TWENTY: [u8; 5] = [0, 0x40, 7, 0x14, 0];
const FORTY: [u8; 5] = [0, 0x40, 7, 7, 0];

struct Radio {
    frequency: [u8; 5],
    mode: [u8; 3],
    tx: bool,
    split: bool,
    cancel_on_frequency: Option<crate::Cancel>,
    ignore_mode: bool,
    echo_ptt: bool,
    commands: Vec<Vec<u8>>,
    lines: Vec<bool>,
}
impl Default for Radio {
    fn default() -> Self {
        Self {
            frequency: TWENTY,
            mode: [1, 0, 1],
            tx: false,
            split: false,
            cancel_on_frequency: None,
            ignore_mode: false,
            echo_ptt: true,
            commands: Vec::new(),
            lines: Vec::new(),
        }
    }
}
impl Radio {
    fn reply(&mut self, cmd: &[u8]) -> Vec<u8> {
        if cmd == [3]
            && let Some(cancel) = self.cancel_on_frequency.take()
        {
            cancel.cancel();
        }
        self.commands.push(cmd.to_vec());
        match cmd {
            [0x1d, 0x19] => vec![0x1d, 0x19, 0, 0x90],
            [3] => [&[3][..], &self.frequency].concat(),
            [5, bcd @ ..] if bcd.len() == 5 => {
                self.frequency.copy_from_slice(bcd);
                vec![0xfb]
            }
            [0x26, 0] => [&[0x26, 0][..], &self.mode].concat(),
            [0x26, 0, mode @ 0..=1, data @ 0..=1, 1] => {
                if !self.ignore_mode {
                    self.mode = [*mode, *data, 1];
                }
                vec![0xfb]
            }
            [0x0f] => vec![0x0f, u8::from(self.split)],
            [0x1c, 0] => vec![0x1c, 0, u8::from(self.tx)],
            [0x1c, 0, state @ 0..=1] => {
                self.tx = *state == 1;
                if self.echo_ptt {
                    cmd.to_vec()
                } else {
                    vec![0xfb]
                }
            }
            _ => vec![0xfa],
        }
    }
}
#[derive(Default)]
struct Wire {
    radio: Arc<Mutex<Radio>>,
    input: VecDeque<u8>,
}
impl Transport for Wire {
    fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
        crate::radio::icom::simulated_idle_clock(start)
    }
    fn write_frame(&mut self, bytes: &[u8], _: Instant) -> Result<()> {
        let [0xfe, 0xfe, 0x88, 0xe0, cmd @ .., 0xfd] = bytes else {
            panic!("bad frame {bytes:x?}")
        };
        let reply = self.radio.lock().unwrap().reply(cmd);
        self.input.extend(bytes);
        self.input.extend([0xfe, 0xfe, 0xe0, 0x88]);
        self.input.extend(reply);
        self.input.push_back(0xfd);
        Ok(())
    }
    fn read_byte(&mut self, _: Instant) -> Result<Option<u8>> {
        self.input
            .pop_front()
            .map(Some)
            .ok_or_else(|| "no reply".into())
    }
}
impl PttTransport for Wire {
    fn set_line(&mut self, kind: PttKind, enabled: bool) -> Result<()> {
        assert_eq!(kind, PttKind::SerialRts);
        let mut r = self.radio.lock().unwrap();
        r.lines.push(enabled);
        r.tx = enabled;
        Ok(())
    }
}

#[test]
fn selected_vfo_tunes_bcd_and_distinguishes_data_from_voice() {
    let peer = Wire::default();
    let radio = peer.radio.clone();
    let mut rig = G90::new_verified(peer, 0x88).unwrap();
    let vfo = ReceiverId("selected".into());
    let mut state = rig.receiver_state(&vfo).unwrap();
    assert_eq!(state.frequency_hz, 14_074_000);
    assert_eq!(state.data_mode, Some(DataMode::Off));
    rig.set_receiver_frequency(&vfo, 7_074_000).unwrap();
    assert_eq!(radio.lock().unwrap().frequency, FORTY);
    state.data_mode = Some(DataMode::Data1);
    state.mode = "LSB".into();
    rig.set_receiver_mode(&vfo, &state).unwrap();
    let read = rig.receiver_state(&vfo).unwrap();
    assert_eq!(
        (read.frequency_hz, read.mode.as_str(), read.data_mode),
        (7_074_000, "LSB", Some(DataMode::Data1))
    );
    assert!(rig.set_receiver_frequency(&vfo, 144_000_000).is_err());
    assert!(
        rig.set_receiver_frequency(&ReceiverId("unselected".into()), 14_074_000)
            .is_err()
    );
    assert_eq!(radio.lock().unwrap().frequency, FORTY);
    radio.lock().unwrap().frequency[0] = 0xab;
    assert!(rig.receiver_state(&vfo).is_err());
}

fn setup() -> (Cat<Wire>, Arc<Mutex<Radio>>) {
    let peer = Wire::default();
    let radio = peer.radio.clone();
    (Cat::new(&preset(XieguG90), peer).unwrap(), radio)
}

#[test]
fn poll_repairs_snapback_follows_dial_and_never_keys() {
    let (mut cat, radio) = setup();
    assert_eq!(cat.poll().unwrap().unwrap().hz, 14_074_000);
    assert_eq!(radio.lock().unwrap().mode, [1, 1, 1]);
    cat.poll().unwrap();
    {
        let mut r = radio.lock().unwrap();
        r.mode = [1, 0, 1];
        r.frequency = FORTY;
    }
    assert_eq!(
        cat.poll().unwrap(),
        Some(Dial {
            hz: 7_074_000,
            lower: false
        })
    );
    let r = radio.lock().unwrap();
    assert_eq!(r.mode, [1, 1, 1]);
    assert_eq!(
        r.commands
            .iter()
            .filter(|cmd| cmd[..] == [0x26, 0, 1, 1, 1])
            .count(),
        2
    );
    assert!(r.lines.is_empty());
    assert!(!r.commands.iter().any(|c| matches!(
        c.as_slice(),
        [5, ..] | [0x1c, 0, _] | [0x1a, ..] | [0x25, ..]
    )));
}

#[test]
fn unconfirmed_data_mode_or_wrong_identity_stops_setup() {
    let (mut cat, radio) = setup();
    radio.lock().unwrap().ignore_mode = true;
    assert!(cat.poll().unwrap_err().to_string().contains("USB-D"));
    let mut peer = Peer::default();
    peer.reply(0x88, &[0x1d, 0x19, 0, 0xa4]);
    let writes = peer.writes.clone();
    assert!(Cat::new(&preset(XieguG90), peer).is_err());
    assert_eq!(writes.lock().unwrap().len(), 1);
    let mut legacy = Peer::default();
    legacy.reply(0x88, &[0xfa]);
    legacy.reply(0x88, &[0x19, 0, 0x70]);
    legacy.reply(0x88, &[3, 0, 0x40, 7, 7, 0]);
    legacy.reply(0x88, &[0xfa]);
    let mut cat = Cat::new(&preset(XieguG90), legacy).unwrap();
    assert!(cat.poll().unwrap_err().to_string().contains("USB-D"));
}

#[test]
fn g90_refuses_to_change_mode_in_tx_or_on_malformed_readback() {
    for (tx, mode) in [(true, [1, 0, 1]), (false, [1, 1, 0]), (false, [3, 1, 1])] {
        let (mut cat, radio) = setup();
        {
            let mut r = radio.lock().unwrap();
            r.tx = tx;
            r.mode = mode;
        }
        assert!(cat.poll().is_err());
        let r = radio.lock().unwrap();
        assert!(
            r.commands
                .iter()
                .all(|c| !matches!(c.as_slice(), [0x26, 0, _, _, _] | [0x1c, 0, _]))
        );
    }
}

#[test]
fn cat_and_rts_share_guards_and_release_on_the_same_transport() {
    for (rts, echo) in [(true, false), (false, true), (false, false)] {
        let (mut cat, radio) = setup();
        radio.lock().unwrap().echo_ptt = echo;
        cat.poll().unwrap();
        let provider = cat.provider().unwrap();
        let acquire = || {
            if rts {
                provider.acquire_rts_for_dial(14_074_000)
            } else {
                provider.acquire_for_dial(14_074_000)
            }
        };
        let ptt = acquire().unwrap();
        assert_eq!(cat.poll().unwrap(), None);
        let permit = ptt.prepare_key().unwrap();
        assert!(ptt.key(permit, Instant::now()).is_err());
        radio.lock().unwrap().mode = [1, 0, 1];
        assert!(ptt.key(permit, deadline()).is_err());
        radio.lock().unwrap().mode = [1, 1, 1];
        radio.lock().unwrap().split = true;
        assert!(ptt.key(permit, deadline()).is_err());
        radio.lock().unwrap().split = false;
        radio.lock().unwrap().frequency = FORTY;
        assert!(ptt.key(permit, deadline()).is_err());
        radio.lock().unwrap().frequency = TWENTY;
        let stop = crate::Cancel::new();
        radio.lock().unwrap().cancel_on_frequency = Some(stop.clone());
        assert!(ptt.key_with_cancel(permit, deadline(), &stop).is_err());
        assert!(stop.is_cancelled());
        assert!(!radio.lock().unwrap().tx);
        ptt.key(permit, deadline()).unwrap();
        assert!(radio.lock().unwrap().tx);
        ptt.release(deadline()).unwrap();
        assert!(ptt.key(permit, deadline()).is_err());
        drop(ptt);
        assert!(cat.poll().unwrap().is_some());
        let r = radio.lock().unwrap();
        assert!(!r.tx);
        let commands: Vec<_> = r
            .commands
            .iter()
            .filter_map(|c| match c.as_slice() {
                [0x1c, 0, n] => Some(*n),
                _ => None,
            })
            .collect();
        if rts {
            assert_eq!(r.lines, [true, false]);
            assert!(commands.is_empty());
        } else {
            assert_eq!(commands, [1, 0]);
            assert!(r.lines.is_empty());
        }
    }
}

#[test]
fn drop_after_key_releases_but_does_not_reissue_an_unverified_lease() {
    for rts in [true, false] {
        let (mut cat, radio) = setup();
        cat.poll().unwrap();
        let provider = cat.provider().unwrap();
        let ptt = if rts {
            provider.acquire_rts_for_dial(14_074_000)
        } else {
            provider.acquire_for_dial(14_074_000)
        }
        .unwrap();
        ptt.key(ptt.prepare_key().unwrap(), deadline()).unwrap();
        drop(ptt);
        assert!(!radio.lock().unwrap().tx);
        assert!(provider.acquire_for_dial(14_074_000).is_err());
    }
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires Hamlib rigctl with model 3088"]
fn hamlib_g90_over_pty() {
    use serialport::SerialPort;
    use std::{
        io::{Read, Write},
        process::{Command, Stdio},
    };
    let (mut master, mut slave) = serialport::TTYPort::pair().unwrap();
    slave.set_exclusive(false).unwrap();
    master.set_timeout(Duration::from_millis(100)).unwrap();
    let path = slave.name().unwrap();
    assert!(path.starts_with("/dev/pts/"));
    let mut child = Command::new("rigctl")
        .args([
            "-m", "3088", "-r", &path, "-s", "19200", "-c", "0x88", "f", "F", "7074000", "T", "1",
            "T", "0",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut radio = Radio::default();
    let until = Instant::now() + Duration::from_secs(12);
    let mut frame = Vec::new();
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= until {
            let _ = child.kill();
            break;
        }
        let mut byte = [0];
        if let Err(e) = master.read_exact(&mut byte) {
            if e.kind() == std::io::ErrorKind::TimedOut {
                continue;
            }
            panic!("{e}");
        }
        frame.push(byte[0]);
        if byte[0] != 0xfd {
            continue;
        }
        let [0xfe, 0xfe, 0x88, controller, cmd @ .., 0xfd] = frame.as_slice() else {
            panic!("invalid frame {frame:x?}")
        };
        // rigctl probes both VFOs on open and close, outside TDIGI's subset.
        let reply = match cmd {
            [0x25, 0] => [&[0x25, 0][..], &radio.frequency].concat(),
            [7, 0..=1] => vec![0xfb],
            [4] => vec![4, 1, 1],
            _ => radio.reply(cmd),
        };
        master.write_all(&frame).unwrap();
        master.write_all(&[0xfe, 0xfe, *controller, 0x88]).unwrap();
        master.write_all(&reply).unwrap();
        master.write_all(&[0xfd]).unwrap();
        frame.clear();
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{:x?}", radio.commands);
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "14074000");
    assert!(
        radio
            .commands
            .iter()
            .any(|c| c[..] == [5, 0, 0x40, 7, 7, 0])
    );
    assert!(
        radio
            .commands
            .windows(2)
            .any(|c| c[0] == [0x1c, 0, 1] && c[1] == [0x1c, 0, 0])
    );
    assert!(!radio.tx);
}
