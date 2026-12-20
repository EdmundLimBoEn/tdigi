//! Deadline-bounded PTT control over Hamlib's rigctld protocol.
use crate::{
    Cancel, Result,
    radio::interfaces::{
        PttControl, PttControllerId, PttKind, PttPermit, allocate_ptt_controller_id,
    },
};
use std::{
    io::{Read, Write},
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

    fn reply(
        &self,
        request: &[u8],
        deadline: Instant,
        check: impl Fn() -> Result<()>,
    ) -> Result<Vec<u8>> {
        let remaining = || {
            deadline
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or("PTT control timed out")
        };
        check()?;
        let mut socket = TcpStream::connect_timeout(&self.address, remaining()?)?;
        let mut written = 0;
        while written < request.len() {
            socket.set_write_timeout(Some(remaining()?))?;
            // The dial check or this connection can outlive the current capture.
            check()?;
            let n = socket.write(&request[written..])?;
            if n == 0 {
                return Err("PTT control closed during write".into());
            }
            written += n;
        }
        let mut reply = Vec::with_capacity(64);
        while reply.len() < 64 {
            socket.set_read_timeout(Some(remaining()?))?;
            let mut byte = [0];
            if socket.read(&mut byte)? == 0 {
                return Err("PTT control closed during reply".into());
            }
            if byte[0] == b'\n' {
                if reply.last() == Some(&b'\r') {
                    reply.pop();
                }
                return Ok(reply);
            }
            reply.push(byte[0]);
        }
        Err("PTT control reply too long".into())
    }

    fn command(&self, key: bool, deadline: Instant, check: impl Fn() -> Result<()>) -> Result<()> {
        let request = if key { b"T 1\n" } else { b"T 0\n" };
        if self.reply(request, deadline, check)? == b"RPRT 0" {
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
        if let Some(expected) = self.expected_dial {
            let split = self.reply(b"s\n", deadline, check)?;
            let frequency = self.reply(b"f\n", deadline, check)?;
            if split != b"0" || std::str::from_utf8(&frequency)?.parse::<u64>()? != expected {
                return Err(crate::transmit::text::BAND_UNAVAILABLE.into());
            }
        }
        self.command(true, deadline, check)?;
        check()
    }
    fn release(&self, deadline: Instant) -> Result<()> {
        self.generation.fetch_add(1, Ordering::AcqRel);
        let _guard = self.lock(deadline)?;
        self.command(false, deadline, || Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::{Arc, mpsc},
    };

    #[test]
    fn mismatched_rig_dial_cannot_key() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::for_dial(listener.local_addr().unwrap(), 14_074_000).unwrap();
        let server = thread::spawn(move || {
            for (expected, response) in
                [("s\n", b"0\n".as_slice()), ("f\n", b"7000000\n".as_slice())]
            {
                let (mut socket, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&socket).read_line(&mut line).unwrap();
                assert_eq!(line, expected);
                socket.write_all(response).unwrap();
            }
            listener.set_nonblocking(true).unwrap();
            listener
        });
        let result = ptt.key(
            ptt.prepare_key().unwrap(),
            Instant::now() + Duration::from_secs(2),
        );
        assert!(result.is_err());
        let listener = server.join().unwrap();
        assert!(listener.accept().is_err());
    }

    #[test]
    fn matching_rig_dial_can_key_and_release() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::for_dial(listener.local_addr().unwrap(), 14_074_000).unwrap();
        let server = thread::spawn(move || {
            for (expected, response) in [
                ("s\n", b"0\n".as_slice()),
                ("f\n", b"14074000\n".as_slice()),
                ("T 1\n", b"RPRT 0\n".as_slice()),
                ("T 0\n", b"RPRT 0\n".as_slice()),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&socket).read_line(&mut line).unwrap();
                assert_eq!(line, expected);
                socket.write_all(response).unwrap();
            }
        });
        ptt.key(
            ptt.prepare_key().unwrap(),
            Instant::now() + Duration::from_secs(2),
        )
        .unwrap();
        ptt.release(Instant::now() + Duration::from_secs(2))
            .unwrap();
        server.join().unwrap();
    }

    #[test]
    fn key_and_release_reach_rigctld_and_invalidate_old_permits() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::new(listener.local_addr().unwrap()).unwrap();
        let server = thread::spawn(move || {
            let mut commands = Vec::new();
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&socket).read_line(&mut line).unwrap();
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
            let (mut first, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&first).read_line(&mut line).unwrap();
            arrived.send(line).unwrap();
            wait.recv_timeout(Duration::from_secs(2)).unwrap();
            first.write_all(b"RPRT 0\n").unwrap();
            let (mut second, _) = listener.accept().unwrap();
            let mut release = String::new();
            BufReader::new(&second).read_line(&mut release).unwrap();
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
            let (mut socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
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

    #[test]
    fn stalled_server_respects_deadline_and_invalidates_prior_key() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ptt = RigctldPtt::new(listener.local_addr().unwrap()).unwrap();
        let permit = ptt.prepare_key().unwrap();
        let server = thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
            assert_eq!(line, "T 0\n");
            thread::sleep(Duration::from_millis(150));
        });
        let start = Instant::now();
        assert!(ptt.release(start + Duration::from_millis(50)).is_err());
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(
            ptt.key(permit, Instant::now() + Duration::from_secs(1))
                .is_err()
        );
        server.join().unwrap();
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
            let (mut socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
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
        while TcpStream::connect_timeout(&address, Duration::from_millis(50)).is_err() {
            assert!(Instant::now() < deadline, "dummy rigctld did not start");
            assert!(
                daemon.0.try_wait().unwrap().is_none(),
                "dummy rigctld exited"
            );
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            daemon.0.try_wait().unwrap().is_none(),
            "dummy rigctld exited"
        );
        let query = |command: &[u8]| {
            let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(1)).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            socket.write_all(command).unwrap();
            let mut line = String::new();
            BufReader::new(socket).read_line(&mut line).unwrap();
            line
        };
        assert_eq!(query(b"_\n").trim(), "Nothing much (dummy)");
        let ptt = RigctldPtt::new(address).unwrap();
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
