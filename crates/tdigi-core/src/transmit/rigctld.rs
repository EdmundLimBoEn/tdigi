//! Deadline-bounded PTT control over Hamlib's rigctld protocol.
use crate::{
    Cancel, Result,
    radio::interfaces::{
        PttControl, PttControllerId, PttKind, PttPermit, allocate_ptt_controller_id,
    },
};
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{
        Mutex, MutexGuard, TryLockError,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub struct RigctldPtt {
    address: SocketAddr,
    id: PttControllerId,
    generation: AtomicU64,
    operation: Mutex<()>,
    expected_dial: Option<u64>,
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "PTT control timed out"))
}

impl RigctldPtt {
    pub fn new(address: SocketAddr) -> Result<Self> {
        Ok(Self {
            address,
            id: allocate_ptt_controller_id()?,
            generation: AtomicU64::new(0),
            operation: Mutex::new(()),
            expected_dial: None,
        })
    }

    pub fn for_dial(address: SocketAddr, dial: u64) -> Result<Self> {
        let mut ptt = Self::new(address)?;
        ptt.expected_dial = Some(dial);
        Ok(ptt)
    }

    fn lock(&self, deadline: Instant) -> Result<MutexGuard<'_, ()>> {
        loop {
            if Instant::now() >= deadline {
                return Err("PTT control timed out".into());
            }
            match self.operation.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(2)),
                Err(TryLockError::Poisoned(error)) => return Ok(error.into_inner()),
            }
        }
    }

    fn request(
        socket: &mut TcpStream,
        request: &[u8],
        deadline: Instant,
        check: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let mut written = 0;
        while written < request.len() {
            socket.set_write_timeout(Some(remaining(deadline)?))?;
            // Connection setup or a partial write can outlive the current capture.
            check()?;
            let n = socket.write(&request[written..])?;
            if n == 0 {
                return Err("PTT control closed during write".into());
            }
            written += n;
        }
        Ok(())
    }

    fn read_line(socket: &mut TcpStream, deadline: Instant) -> Result<Vec<u8>> {
        let mut reply = Vec::with_capacity(64);
        while reply.len() < 64 {
            socket.set_read_timeout(Some(remaining(deadline)?))?;
            let mut byte = [0];
            if socket.read(&mut byte)? == 0 {
                return Err("PTT control closed during reply".into());
            }
            if byte[0] == b'\n' {
                remaining(deadline)?;
                if reply.last() == Some(&b'\r') {
                    reply.pop();
                }
                return Ok(reply);
            }
            reply.push(byte[0]);
        }
        Err("PTT control reply too long".into())
    }

    // End every extended reply at RPRT and check the command label. A
    // delayed line from a split query cannot stand in for a dial reading.
    fn at_dial(
        socket: &mut TcpStream,
        dial: u64,
        deadline: Instant,
        check: &impl Fn() -> Result<()>,
    ) -> Result<bool> {
        Self::request(socket, b"+s\n", deadline, check)?;
        if Self::read_line(socket, deadline)? != b"get_split_vfo:"
            || Self::read_line(socket, deadline)? != b"Split: 0"
        {
            return Ok(false);
        }
        let line = Self::read_line(socket, deadline)?;
        let Some(vfo) = line.strip_prefix(b"TX VFO: ") else {
            return Ok(false);
        };
        if !Self::known_vfo(vfo) || Self::read_line(socket, deadline)? != b"RPRT 0" {
            return Ok(false);
        }

        Self::request(socket, b"+f\n", deadline, check)?;
        Ok(Self::read_line(socket, deadline)? == b"get_freq:"
            && Self::read_line(socket, deadline)? == format!("Frequency: {dial}").as_bytes()
            && Self::read_line(socket, deadline)? == b"RPRT 0")
    }

    fn transmit_offset_clear(
        socket: &mut TcpStream,
        deadline: Instant,
        check: &impl Fn() -> Result<()>,
    ) -> Result<bool> {
        // XIT activation and its stored Hz value are independent. Some backends
        // expose only the value, which is sufficient when it is exactly zero.
        Self::request(socket, b"+u XIT\n", deadline, check)?;
        if Self::read_line(socket, deadline)? != b"get_func: XIT" {
            return Ok(false);
        }
        match Self::read_line(socket, deadline)?.as_slice() {
            b"0" => return Ok(Self::read_line(socket, deadline)? == b"RPRT 0"),
            b"1" if Self::read_line(socket, deadline)? == b"RPRT 0" => {}
            b"RPRT -1" | b"RPRT -4" | b"RPRT -11" => {}
            _ => return Ok(false),
        }
        Self::request(socket, b"+z\n", deadline, check)?;
        Ok(Self::read_line(socket, deadline)? == b"get_xit:"
            && Self::read_line(socket, deadline)? == b"XIT: 0"
            && Self::read_line(socket, deadline)? == b"RPRT 0")
    }

    fn known_vfo(vfo: &[u8]) -> bool {
        // Hamlib's rig_strvfo vocabulary excludes truncated names and bare numbers.
        matches!(
            vfo,
            b"VFOA"
                | b"VFOB"
                | b"VFOC"
                | b"currVFO"
                | b"MEM"
                | b"VFO"
                | b"TX"
                | b"RX"
                | b"Main"
                | b"MainA"
                | b"MainB"
                | b"MainC"
                | b"Sub"
                | b"SubA"
                | b"SubB"
                | b"SubC"
                | b"None"
                | b"otherVFO"
                | b"AllVFOs"
        )
    }

    fn command(
        socket: &mut TcpStream,
        request: &[u8],
        deadline: Instant,
        check: impl Fn() -> Result<()>,
    ) -> Result<()> {
        Self::request(socket, request, deadline, check)?;
        if request == b"+T 1\n" && Self::read_line(socket, deadline)? != b"set_ptt: 1" {
            return Err("PTT control rejected command".into());
        }
        if Self::read_line(socket, deadline)? == b"RPRT 0" {
            Ok(())
        } else {
            Err("PTT control rejected command".into())
        }
    }
}

impl PttControl for RigctldPtt {
    fn kind(&self) -> PttKind {
        PttKind::Cat
    }
    fn prepare_key(&self) -> Result<PttPermit> {
        Ok(PttPermit {
            controller_id: self.id,
            generation: self.generation.load(Ordering::Acquire),
        })
    }
    fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
        self.key_with_cancel(permit, deadline, &Cancel::new())
    }

    fn key_with_cancel(&self, permit: PttPermit, deadline: Instant, cancel: &Cancel) -> Result<()> {
        let _guard = self.lock(deadline)?;
        let check = || -> Result<()> {
            if cancel.is_cancelled()
                || permit.controller_id != self.id
                || permit.generation != self.generation.load(Ordering::Acquire)
            {
                return Err("PTT key superseded".into());
            }
            Ok(())
        };
        check()?;
        let mut socket = TcpStream::connect_timeout(&self.address, remaining(deadline)?)?;
        let request: &[u8] = if let Some(expected) = self.expected_dial {
            if !Self::at_dial(&mut socket, expected, deadline, &check)?
                || !Self::transmit_offset_clear(&mut socket, deadline, &check)?
            {
                return Err(crate::transmit::text::BAND_UNAVAILABLE.into());
            }
            b"+T 1\n"
        } else {
            b"T 1\n"
        };
        Self::command(&mut socket, request, deadline, check)?;
        check()
    }
    fn release(&self, deadline: Instant) -> Result<()> {
        self.generation.fetch_add(1, Ordering::AcqRel);
        let _guard = self.lock(deadline)?;
        let mut socket = TcpStream::connect_timeout(&self.address, remaining(deadline)?)?;
        Self::command(&mut socket, b"T 0\n", deadline, || Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, ErrorKind},
        net::TcpListener,
        sync::{Arc, mpsc},
    };

    const SPLIT_OFF: &[u8] = b"get_split_vfo:\nSplit: 0\nTX VFO: VFOB\nRPRT 0\n";
    const ON_DIAL: &[u8] = b"get_freq:\nFrequency: 14074000\nRPRT 0\n";
    const XIT_OFF: &[u8] = b"get_func: XIT\n0\nRPRT 0\n";
    const KEYED: &[u8] = b"set_ptt: 1\nRPRT 0\n";

    fn accept_connection(listener: &TcpListener) -> TcpStream {
        const GUARD: Duration = Duration::from_secs(4);
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + GUARD;
        let socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "missing rigctld connection");
                    thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("rigctld accept failed: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(GUARD)).unwrap();
        socket.set_write_timeout(Some(GUARD)).unwrap();
        socket
    }

    fn receive_command(listener: &TcpListener) -> (TcpStream, String) {
        let socket = accept_connection(listener);
        let mut line = String::new();
        BufReader::new(&socket).read_line(&mut line).unwrap();
        assert!(line.ends_with('\n'), "incomplete rigctld command: {line:?}");
        (socket, line)
    }

    fn check_dial(
        split: impl Fn(&mut TcpStream) + Send + 'static,
        frequency: &'static [u8],
        key_reply: &'static [u8],
        timeout: Duration,
    ) -> (Result<()>, Vec<String>) {
        check_guarded_ptt(split, frequency, XIT_OFF, None, key_reply, timeout)
    }

    fn check_guarded_ptt(
        split: impl Fn(&mut TcpStream) + Send + 'static,
        frequency: &'static [u8],
        active: &'static [u8],
        offset: Option<&'static [u8]>,
        key_reply: &'static [u8],
        timeout: Duration,
    ) -> (Result<()>, Vec<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::for_dial(listener.local_addr().unwrap(), 14_074_000).unwrap();
        let server = thread::spawn(move || {
            let mut commands = Vec::new();
            for index in 0..2 {
                let mut socket = accept_connection(&listener);
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        // An early rejection can leave the rest of the reply unread.
                        Err(e) if e.kind() == ErrorKind::ConnectionReset => break,
                        Ok(_) => {}
                        Err(e) => panic!("could not read command: {e}"),
                    }
                    match (index, line.as_str()) {
                        (0, "+s\n") => split(&mut socket),
                        (0, "+f\n") => socket.write_all(frequency).unwrap(),
                        (0, "+u XIT\n") => socket.write_all(active).unwrap(),
                        (0, "+z\n") => {
                            let reply = offset.expect("unexpected XIT offset query");
                            socket.write_all(reply).unwrap();
                            if !reply.ends_with(b"\n") {
                                let _ = socket.shutdown(std::net::Shutdown::Write);
                            }
                        }
                        (0, "+T 1\n") => socket.write_all(key_reply).unwrap(),
                        (1, "T 0\n") => socket.write_all(b"RPRT 0\n").unwrap(),
                        _ => panic!("unexpected command {index} {line:?}"),
                    }
                    commands.push(line);
                }
            }
            commands
        });
        let result = ptt.key(ptt.prepare_key().unwrap(), Instant::now() + timeout);
        ptt.release(Instant::now() + Duration::from_secs(2))
            .unwrap();
        (result, server.join().unwrap())
    }

    #[test]
    fn audio_loss_and_disconnected_release_require_a_confirmed_retry() {
        use crate::{
            radio::interfaces::{TxAudioSink, TxAudioStop},
            transmit::controller::{Controller, UnconfirmedOutput},
        };
        use std::sync::atomic::AtomicBool;

        struct Output(Arc<AtomicBool>);
        impl TxAudioStop for Output {
            fn mute(&self) {
                self.0.store(true, Ordering::Release);
            }
            fn stop(&self, _: Instant) -> Result<()> {
                Ok(())
            }
        }
        impl TxAudioSink for Output {
            fn rate_hz(&self) -> u32 {
                12_000
            }
            fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
                Arc::new(Output(self.0.clone()))
            }
            fn write_audio(&mut self, _: &[f32], _: &Cancel, _: Instant) -> Result<()> {
                assert!(!self.0.load(Ordering::Acquire));
                Err("audio device removed".into())
            }
            fn finish(&mut self, _: &Cancel, _: Instant) -> Result<()> {
                unreachable!()
            }
            fn abort(&mut self, _: Instant) -> Result<()> {
                Ok(())
            }
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::new(listener.local_addr().unwrap()).unwrap();
        let muted = Arc::new(AtomicBool::new(false));
        let mut sink = Output(muted.clone());
        let server = thread::spawn(move || {
            // Startup, key, lost OFF acknowledgement, Stop retry, drop.
            for (index, command) in ["T 0\n", "T 1\n", "T 0\n", "T 0\n", "T 0\n"]
                .iter()
                .enumerate()
            {
                let (mut socket, line) = receive_command(&listener);
                assert_eq!(line, *command);
                if index == 2 {
                    assert!(muted.load(Ordering::Acquire));
                    continue;
                }
                socket.write_all(b"RPRT 0\n").unwrap();
            }
        });
        let controller = Controller::new(Arc::new(ptt), Duration::from_secs(3)).unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.transmit.enabled = true;
        settings.station.call = "K0EDL".into();
        controller.enable(&settings).unwrap();
        let start = Instant::now() + Duration::from_millis(200);
        assert_eq!(
            controller
                .transmit(&mut sink, &[0.25; 120], start)
                .unwrap_err()
                .to_string(),
            "audio device removed"
        );
        assert_eq!(controller.output_status().1, Some(UnconfirmedOutput::Ptt));
        assert!(controller.reset_fault().is_err());
        assert!(controller.enable(&settings).is_err());
        controller.stop().unwrap();
        assert_eq!(controller.output_status().1, None);
        controller.reset_fault().unwrap();
        drop(controller);
        server.join().unwrap();
    }

    #[test]
    fn matching_rig_dial_can_key_and_release() {
        for vfo in ["VFOB", "currVFO", "MainA", "SubB"] {
            let (result, commands) = check_dial(
                move |socket| {
                    let reply =
                        format!("get_split_vfo:\r\nSplit: 0\r\nTX VFO: {vfo}\r\nRPRT 0\r\n");
                    for fragment in reply.as_bytes().chunks(2) {
                        socket.write_all(fragment).unwrap();
                    }
                },
                ON_DIAL,
                KEYED,
                Duration::from_secs(2),
            );
            result.unwrap();
            assert_eq!(commands, ["+s\n", "+f\n", "+u XIT\n", "+T 1\n", "T 0\n"]);
        }
    }

    #[test]
    fn guarded_ptt_requires_no_effective_transmit_offset() {
        const ON: &[u8] = b"get_func: XIT\n1\nRPRT 0\n";
        const ZERO: &[u8] = b"get_xit:\nXIT: 0\nRPRT 0\n";
        type Case = (&'static [u8], Option<&'static [u8]>, bool);
        let cases: &[Case] = &[
            (ON, Some(b"get_xit:\nXIT: 1500\nRPRT 0\n"), false),
            (
                b"get_func: XIT\r\n1\r\nRPRT 0\r\n",
                Some(b"get_xit:\r\nXIT: -1\r\nRPRT 0\r\n"),
                false,
            ),
            (ON, Some(b"get_xit:\r\nXIT: 0\r\nRPRT 0\r\n"), true),
            (b"get_func: XIT\r\n0\r\nRPRT 0\r\n", None, true),
            (b"get_func: XIT\nRPRT -1\n", Some(ZERO), true),
            (b"get_func: XIT\nRPRT -4\n", Some(ZERO), true),
            (b"get_func: XIT\nRPRT -11\n", Some(ZERO), true),
            (
                b"get_func: XIT\nRPRT -11\n",
                Some(b"get_xit:\nXIT: 1500\nRPRT 0\n"),
                false,
            ),
            (
                b"get_func: XIT\nRPRT -4\n",
                Some(b"get_xit:\nXIT: 42\nRPRT 0\n"),
                false,
            ),
            (
                b"get_func: XIT\nRPRT -1\n",
                Some(b"get_xit:\nRPRT -11\n"),
                false,
            ),
            (b"get_func: XIT\nRPRT -9\n", None, false),
            (b"get_func: XIT\nRPRT 0\n", None, false),
            (b"get_func: XIT\n2\nRPRT 0\n", None, false),
            (b"get_func: XIT\n0 \nRPRT 0\n", None, false),
            (b"get_func: RIT\n0\nRPRT 0\n", None, false),
            (b"get_func: XIT\n0\nRPRT -9\n", None, false),
            (b"get_func: XIT\n1\nRPRT -4\n", None, false),
            (ON, Some(b"get_xit:\nRPRT 0\n"), false),
            (ON, Some(b"get_xit:\nXIT: 0\0\nRPRT 0\n"), false),
            (ON, Some(b"get_xit:\nXIT: 0"), false),
            (ON, Some(b"get_xit:\nXIT: 00\nRPRT 0\n"), false),
            (ON, Some(b"get_xit:\nXIT: 0.0\nRPRT 0\n"), false),
            (ON, Some(b""), false),
            (ON, Some(b"get_rit:\nXIT: 0\nRPRT 0\n"), false),
            (ON, Some(b"get_xit:\nRIT: 0\nRPRT 0\n"), false),
            (ON, Some(b"get_xit:\nXIT: 0\nRPRT -9\n"), false),
        ];
        for &(active, offset, allowed) in cases {
            let (result, commands) = check_guarded_ptt(
                |socket| socket.write_all(SPLIT_OFF).unwrap(),
                ON_DIAL,
                active,
                offset,
                KEYED,
                Duration::from_secs(2),
            );
            let mut expected = vec!["+s\n", "+f\n", "+u XIT\n"];
            if offset.is_some() {
                expected.push("+z\n");
            }
            if allowed {
                expected.push("+T 1\n");
            }
            expected.push("T 0\n");
            assert_eq!(commands, expected, "{active:?}, {offset:?}");
            if allowed {
                result.unwrap();
            } else {
                let reason = if offset.is_some_and(|reply| !reply.ends_with(b"\n")) {
                    "PTT control closed during reply"
                } else {
                    crate::transmit::text::BAND_UNAVAILABLE
                };
                assert_eq!(
                    result.unwrap_err().to_string(),
                    reason,
                    "{active:?}, {offset:?}"
                );
            }
        }
    }

    #[test]
    fn invalid_or_incomplete_split_cannot_key() {
        for reply in [
            b"0\n".as_slice(),
            b"0\nRPRT -9\n",
            b"get_split_vfo:\nSplit: 0\n",
            b"get_split_vfo:\nSplit: 0\nTX VFO: VFOB",
            b"get_split_vfo:\nSplit: 0\nTX VFO: VFOB\n",
            b"get_split_vfo:\nSplit: 0\nTX VFO: VFOB\nRPRT -9\n",
            b"get_split_vfo:\nSplit: 0\nTX VFO: VF\nRPRT 0\n",
            b"get_split_vfo:\nSplit: 0\nTX VFO: VFO\xff\nRPRT 0\n",
            b"get_split_vfo:\nSplit: 0\nTX VFO: 14074000\nRPRT 0\n",
            b"get_split_vfo:\nSplit: 1\nTX VFO: VFOB\nRPRT 0\n",
        ] {
            let (result, commands) = check_dial(
                move |socket| {
                    socket.write_all(reply).unwrap();
                    let _ = socket.shutdown(std::net::Shutdown::Write);
                },
                ON_DIAL,
                KEYED,
                Duration::from_secs(2),
            );
            assert_eq!(commands, ["+s\n", "T 0\n"], "{reply:?}");
            assert!(result.is_err());
        }
    }

    #[test]
    fn mismatched_rig_dial_cannot_key() {
        for reply in [
            b"get_freq:\nFrequency: 7074000\nRPRT 0\n".as_slice(),
            b"get_freq:\nFrequency: 14074000\nRPRT -9\n",
            b"get_freq:\nFrequency: 14074000\nextra\nRPRT 0\n",
            b"get_freq:\nFrequency: +14074000\nRPRT 0\n",
            b"get_split_freq:\nFrequency: 14074000\nRPRT 0\n",
            b"RPRT -9\n",
        ] {
            let (result, commands) = check_dial(
                |socket| socket.write_all(SPLIT_OFF).unwrap(),
                reply,
                KEYED,
                Duration::from_secs(2),
            );
            assert_eq!(commands, ["+s\n", "+f\n", "T 0\n"]);
            assert!(result.is_err());
        }
    }

    #[test]
    fn a_late_split_line_cannot_replace_the_frequency_reply() {
        // Send the stray line only after the client has issued the dial query.
        let (result, commands) = check_dial(
            |socket| socket.write_all(SPLIT_OFF).unwrap(),
            b"14074000\nget_freq:\nFrequency: 7074000\nRPRT 0\n",
            KEYED,
            Duration::from_secs(2),
        );
        assert_eq!(commands, ["+s\n", "+f\n", "T 0\n"]);
        assert!(result.is_err());
    }

    #[test]
    fn key_needs_its_own_acknowledgement() {
        for reply in [
            b"RPRT 0\n".as_slice(),
            b"set_ptt: 0\nRPRT 0\n",
            b"set_ptt: 1\nRPRT -6\n",
        ] {
            let (result, commands) = check_dial(
                |socket| socket.write_all(SPLIT_OFF).unwrap(),
                ON_DIAL,
                reply,
                Duration::from_secs(2),
            );
            assert!(result.is_err());
            assert_eq!(commands, ["+s\n", "+f\n", "+u XIT\n", "+T 1\n", "T 0\n"]);
        }
    }

    fn expect_disconnect(socket: &mut TcpStream) {
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert_eq!(socket.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn split_errors_and_overlong_lines_fail_without_waiting_for_more_bytes() {
        let overlong = [b"get_split_vfo:\nSplit: 0\n".as_slice(), &[b'V'; 64]].concat();
        for reply in [
            b"RPRT -9\n".to_vec(),
            b"get_split_vfo:\nSplit: 1\n".to_vec(),
            overlong,
        ] {
            let (result, commands) = check_dial(
                move |socket| {
                    socket.write_all(&reply).unwrap();
                    expect_disconnect(socket);
                },
                ON_DIAL,
                KEYED,
                Duration::from_secs(4),
            );
            assert_eq!(commands, ["+s\n", "T 0\n"]);
            assert!(result.is_err());
        }
    }

    #[test]
    fn stalled_split_vfo_respects_key_deadline() {
        let (result, commands) = check_dial(
            |socket| {
                socket
                    .write_all(b"get_split_vfo:\nSplit: 0\nTX VFO: VF")
                    .unwrap();
                expect_disconnect(socket);
            },
            ON_DIAL,
            KEYED,
            Duration::from_millis(200),
        );
        assert_eq!(commands, ["+s\n", "T 0\n"]);
        let error = result.unwrap_err().downcast::<io::Error>().unwrap();
        assert!(matches!(
            error.kind(),
            ErrorKind::TimedOut | ErrorKind::WouldBlock
        ));
    }

    #[test]
    fn key_and_release_reach_rigctld_and_invalidate_old_permits() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::new(listener.local_addr().unwrap()).unwrap();
        let server = thread::spawn(move || {
            let mut commands = Vec::new();
            for _ in 0..2 {
                let (mut socket, line) = receive_command(&listener);
                commands.push(line);
                socket.write_all(b"RPRT 0\n").unwrap();
            }
            commands
        });
        let old = ptt.prepare_key().unwrap();
        ptt.key(old, Instant::now() + Duration::from_secs(2))
            .unwrap();
        ptt.release(Instant::now() + Duration::from_secs(2))
            .unwrap();
        assert!(
            ptt.key(old, Instant::now() + Duration::from_secs(1))
                .is_err()
        );
        assert_eq!(server.join().unwrap(), ["T 1\n", "T 0\n"]);
    }

    #[test]
    fn stop_invalidates_key_waiting_for_an_inflight_operation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = Arc::new(RigctldPtt::new(listener.local_addr().unwrap()).unwrap());
        let (arrived, recv) = mpsc::channel();
        let (proceed, wait) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut first, line) = receive_command(&listener);
            arrived.send(line).unwrap();
            wait.recv_timeout(Duration::from_secs(2)).unwrap();
            first.write_all(b"RPRT 0\n").unwrap();
            let (mut second, release) = receive_command(&listener);
            second.write_all(b"RPRT 0\n").unwrap();
            release
        });
        let permit = ptt.prepare_key().unwrap();
        let key = ptt.clone();
        let keyed = thread::spawn(move || key.key(permit, Instant::now() + Duration::from_secs(2)));
        assert_eq!(recv.recv_timeout(Duration::from_secs(1)).unwrap(), "T 1\n");
        let release = ptt.clone();
        let stopped =
            thread::spawn(move || release.release(Instant::now() + Duration::from_secs(2)));
        let deadline = Instant::now() + Duration::from_secs(1);
        while ptt.generation.load(Ordering::Acquire) == permit.generation {
            assert!(
                Instant::now() < deadline,
                "release did not invalidate the permit"
            );
            thread::yield_now();
        }
        proceed.send(()).unwrap();
        assert!(keyed.join().unwrap().is_err());
        stopped.join().unwrap().unwrap();
        assert_eq!(server.join().unwrap(), "T 0\n");
    }

    #[test]
    fn rejection_and_timeout_never_report_success() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::new(listener.local_addr().unwrap()).unwrap();
        let server = thread::spawn(move || {
            let (mut socket, line) = receive_command(&listener);
            assert_eq!(line, "T 0\n");
            socket.write_all(b"RPRT -1\n").unwrap();
        });
        assert!(
            ptt.release(Instant::now() + Duration::from_secs(1))
                .is_err()
        );
        server.join().unwrap();
        assert!(ptt.key(ptt.prepare_key().unwrap(), Instant::now()).is_err());
    }

    #[test]
    fn rejects_a_permit_from_another_radio_backend() {
        let radio = crate::radio::loopback::LoopbackTx::default();
        let foreign = radio.ptt().prepare_key().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::new(listener.local_addr().unwrap()).unwrap();
        assert!(
            ptt.key(foreign, Instant::now() + Duration::from_secs(1))
                .is_err()
        );
    }

    fn assert_superseded(ptt: &RigctldPtt, permit: PttPermit, listener: &TcpListener) {
        let error = ptt
            .key(permit, Instant::now() + Duration::from_secs(1))
            .unwrap_err();
        assert_eq!(error.to_string(), "PTT key superseded");
        listener.set_nonblocking(true).unwrap();
        assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn expired_release_invalidates_prior_key_without_connecting() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::new(listener.local_addr().unwrap()).unwrap();
        let permit = ptt.prepare_key().unwrap();
        let error = ptt.release(Instant::now()).unwrap_err();
        assert_eq!(error.to_string(), "PTT control timed out");
        assert_superseded(&ptt, permit, &listener);
    }

    #[test]
    fn stalled_server_respects_deadline_and_invalidates_prior_key() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::new(listener.local_addr().unwrap()).unwrap();
        let permit = ptt.prepare_key().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, line) = receive_command(&listener);
            assert_eq!(line, "T 0\n");
            expect_disconnect(&mut socket);
            listener
        });
        let start = Instant::now();
        let error = ptt.release(start + Duration::from_millis(50)).unwrap_err();
        let elapsed = start.elapsed();
        let listener = server.join().unwrap();
        assert!(
            error.to_string() == "PTT control timed out"
                || error.downcast_ref::<io::Error>().is_some_and(|e| matches!(
                    e.kind(),
                    ErrorKind::TimedOut | ErrorKind::WouldBlock
                )),
            "unexpected release error: {error}"
        );
        assert!(elapsed < Duration::from_secs(1), "release took {elapsed:?}");
        assert_superseded(&ptt, permit, &listener);
    }

    #[test]
    fn release_still_works_after_a_control_operation_panics() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = Arc::new(RigctldPtt::new(listener.local_addr().unwrap()).unwrap());
        let poisoned = ptt.clone();
        let _ = thread::spawn(move || {
            let _guard = poisoned.operation.lock().unwrap();
            panic!("operation panic");
        })
        .join();
        let server = thread::spawn(move || {
            let (mut socket, line) = receive_command(&listener);
            socket.write_all(b"RPRT 0\n").unwrap();
            line
        });
        ptt.release(Instant::now() + Duration::from_secs(2))
            .unwrap();
        assert_eq!(server.join().unwrap(), "T 0\n");
    }

    #[test]
    #[ignore = "requires Hamlib rigctld with its dummy rig"]
    fn real_rigctld_dummy_reports_key_and_release() {
        use std::process::{Child, Command, Stdio};
        struct Daemon(Child);
        impl Drop for Daemon {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = reservation.local_addr().unwrap();
        drop(reservation);
        let mut daemon = Daemon(
            Command::new("rigctld")
                .args([
                    "-m",
                    "1",
                    "-P",
                    "RIG",
                    "-T",
                    "127.0.0.1",
                    "-t",
                    &address.port().to_string(),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut observer = loop {
            if let Ok(socket) = TcpStream::connect_timeout(&address, Duration::from_millis(50)) {
                break BufReader::new(socket);
            }
            assert!(Instant::now() < deadline, "dummy rigctld did not start");
            assert!(
                daemon.0.try_wait().unwrap().is_none(),
                "dummy rigctld exited"
            );
            thread::sleep(Duration::from_millis(10));
        };
        assert!(
            daemon.0.try_wait().unwrap().is_none(),
            "dummy rigctld exited"
        );
        observer
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut query = |command: &[u8]| {
            observer.get_mut().write_all(command).unwrap();
            let mut line = String::new();
            observer.read_line(&mut line).unwrap();
            line
        };
        assert_eq!(query(b"_\n").trim(), "Nothing much (dummy)");
        let dial = query(b"f\n").trim().parse().unwrap();
        let ptt = RigctldPtt::for_dial(address, dial).unwrap();
        ptt.key(
            ptt.prepare_key().unwrap(),
            Instant::now() + Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(query(b"t\n").trim(), "1");
        ptt.release(Instant::now() + Duration::from_secs(2))
            .unwrap();
        assert_eq!(query(b"t\n").trim(), "0");
    }
}
