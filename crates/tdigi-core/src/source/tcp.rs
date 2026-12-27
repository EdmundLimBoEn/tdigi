use crate::{Cancel, Cancelled, Result};
use std::{
    io::{self, ErrorKind},
    net::{TcpStream, ToSocketAddrs},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub(super) const TIMEOUT_ERROR: &str = "Receiver timed out. Check the address and try again.";
pub(super) const POLL_WAIT: Duration = Duration::from_millis(5);

pub(super) fn check_budget(cancel: &Cancel, deadline: Instant) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    if Instant::now() >= deadline {
        return Err(TIMEOUT_ERROR.into());
    }
    Ok(())
}

pub(super) fn connect(
    endpoint: impl ToSocketAddrs + Send + 'static,
    cancel: &Cancel,
    deadline: Instant,
) -> Result<TcpStream> {
    check_budget(cancel, deadline)?;
    // The system resolver can block beyond our deadline. The worker owns only
    // the address; dropping the channel abandons any pending result or socket.
    let (tx, rx) = mpsc::sync_channel(1);
    let worker_cancel = cancel.clone();
    thread::Builder::new().spawn(move || {
        let connect = || -> Result<TcpStream> {
            let addresses: Vec<_> = endpoint.to_socket_addrs()?.collect();
            let mut last_error = io::Error::from(ErrorKind::AddrNotAvailable);
            for (i, addr) in addresses.iter().enumerate() {
                check_budget(&worker_cancel, deadline)?;
                let budget = deadline.saturating_duration_since(Instant::now())
                    / u32::try_from(addresses.len() - i).unwrap_or(u32::MAX);
                if budget.is_zero() {
                    return Err(TIMEOUT_ERROR.into());
                }
                match TcpStream::connect_timeout(addr, budget) {
                    Ok(tcp) => return Ok(tcp),
                    Err(error) => last_error = error,
                }
            }
            Err(last_error.into())
        };
        let _ = tx.send(connect());
    })?;
    loop {
        check_budget(cancel, deadline)?;
        match rx.recv_timeout(POLL_WAIT.min(deadline.saturating_duration_since(Instant::now()))) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            result => {
                check_budget(cancel, deadline)?;
                return result?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{SocketAddr, TcpListener};

    #[test]
    fn cancelling_a_pending_lookup_cannot_open_a_late_connection() {
        struct HeldAddress {
            address: SocketAddr,
            cancel: Cancel,
            release: mpsc::Receiver<()>,
            _alive: mpsc::Sender<()>,
        }

        impl ToSocketAddrs for HeldAddress {
            type Iter = std::iter::Once<SocketAddr>;

            fn to_socket_addrs(&self) -> io::Result<Self::Iter> {
                self.cancel.cancel();
                self.release
                    .recv_timeout(Duration::from_secs(10))
                    .map_err(io::Error::other)?;
                Ok(std::iter::once(self.address))
            }
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let cancel = Cancel::new();
        let (resume, release) = mpsc::channel();
        let (alive, finished) = mpsc::channel();
        let endpoint = HeldAddress {
            address: listener.local_addr().unwrap(),
            cancel: cancel.clone(),
            release,
            _alive: alive,
        };
        let result = connect(endpoint, &cancel, Instant::now() + Duration::from_secs(5));
        assert!(result.unwrap_err().is::<Cancelled>());
        // The caller must be free to return before name resolution finishes.
        resume.send(()).unwrap();
        assert_eq!(
            finished.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }
}
