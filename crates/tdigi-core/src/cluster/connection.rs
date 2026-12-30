use super::{Message, parse};
use crate::{Cancel, Result, reporter::valid_call};
use socket2::{SockRef, TcpKeepalive};
use std::{
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub enum Event {
    Connecting,
    Online,
    Message(Message),
    Retry(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    address: String,
    call: String,
    backfill: bool,
}

impl Login {
    pub fn new(address: &str, call: &str, backfill: bool) -> Result<Self> {
        if !valid_call(call) {
            return Err("Enter a valid My Call in General settings to use the DX cluster.".into());
        }
        let invalid = "Enter the cluster host and port, for example localhost:7300.";
        let (host, port) = address.rsplit_once(':').ok_or(invalid)?;
        if host.is_empty()
            || host.len() > 253
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
            || port.parse::<u16>().unwrap_or(0) == 0
        {
            return Err(invalid.into());
        }
        Ok(Self {
            address: address.to_owned(),
            call: call.trim().to_ascii_uppercase(),
            backfill,
        })
    }

    pub fn run(&self, cancel: &Cancel, mut emit: impl FnMut(Event)) {
        let mut delay = 1;
        while !cancel.is_cancelled() {
            emit(Event::Connecting);
            let started = Instant::now();
            if let Err(error) = self.session(cancel, &mut emit) {
                if cancel.is_cancelled() {
                    break;
                }
                emit(Event::Retry(error.to_string()));
                if started.elapsed() >= Duration::from_secs(60) {
                    delay = 1;
                }
                for _ in 0..delay * 10 {
                    if cancel.is_cancelled() {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                delay = (delay * 2).min(120);
            }
        }
    }

    fn session(&self, cancel: &Cancel, emit: &mut impl FnMut(Event)) -> Result<()> {
        let mut result = Err(io::Error::other("No cluster address found"));
        for addr in self.address.to_socket_addrs()? {
            if cancel.is_cancelled() {
                return Ok(());
            }
            result = TcpStream::connect_timeout(&addr, Duration::from_secs(8));
            if result.is_ok() {
                break;
            }
        }
        let mut stream = result?;
        // TCP probes keep idle links alive without posting anything to the node.
        SockRef::from(&stream)
            .set_tcp_keepalive(&TcpKeepalive::new().with_time(Duration::from_secs(60)))?;
        stream.set_read_timeout(Some(Duration::from_millis(250)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let start = Instant::now();
        let mut input = Telnet::default();
        let mut bytes = [0; 4096];
        let mut sent = false;
        let mut online = false;
        while !cancel.is_cancelled() {
            if !online && start.elapsed() > Duration::from_secs(45) {
                return Err("Cluster login timed out".into());
            }
            let len = match stream.read(&mut bytes) {
                Ok(0) => return Err("Cluster disconnected".into()),
                Ok(n) => n,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut
                            | io::ErrorKind::WouldBlock
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            for &byte in &bytes[..len] {
                if cancel.is_cancelled() {
                    return Ok(());
                }
                let Some(line) = input.feed(byte, !sent, &self.call) else {
                    continue;
                };
                let line = line.trim();
                if !sent {
                    if login_prompt(line) {
                        stream.write_all(format!("{}\r\n", self.call).as_bytes())?;
                        sent = true;
                    }
                    continue;
                }
                let message = parse(line);
                if !online && (message.is_some() || node_prompt(line, &self.call)) {
                    online = true;
                    emit(Event::Online);
                    if self.backfill {
                        stream.write_all(b"sh/dx 30\r\n")?;
                    }
                }
                if let Some(message) = message {
                    emit(Event::Message(message))
                }
            }
        }
        Ok(())
    }
}

fn node_prompt(line: &str, call: &str) -> bool {
    let line = line.trim();
    line.ends_with('>')
        && (line == ">"
            || line
                .split_ascii_whitespace()
                .next()
                .is_some_and(|word| word.trim_end_matches('>').eq_ignore_ascii_case(call)))
}

fn login_prompt(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    ["login:", "callsign:", "call sign:", "call:"]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

#[derive(Default)]
enum State {
    #[default]
    Text,
    Command,
    Option,
    Sub,
    SubCommand,
}

#[derive(Default)]
struct Telnet {
    state: State,
    buf: String,
    overflow: bool,
}

impl Telnet {
    // Strip IAC negotiations and subnegotiations, including across TCP reads.
    fn feed(&mut self, byte: u8, login: bool, call: &str) -> Option<String> {
        use State::*;
        self.state = match (&self.state, byte) {
            (Text, 255) => Command,
            (Command, 251..=254) => Option,
            (Command, 250) => Sub,
            (Command | Option, _) | (SubCommand, 240) => Text,
            (Sub, 255) => SubCommand,
            (Sub | SubCommand, _) => Sub,
            (Text, b'\r' | b'\n') => {
                let line = std::mem::take(&mut self.buf);
                let overflow = std::mem::take(&mut self.overflow);
                return (!line.is_empty() && !overflow).then_some(line);
            }
            (Text, b' '..=b'~' | b'\t') => {
                if self.buf.len() == 2048 {
                    self.overflow = true;
                }
                if !self.overflow {
                    self.buf.push(byte as char);
                    if (login && byte == b':' && login_prompt(&self.buf))
                        || (!login && byte == b'>' && node_prompt(&self.buf, call))
                    {
                        return Some(std::mem::take(&mut self.buf));
                    }
                }
                Text
            }
            (Text, _) => Text,
        };
        None
    }
}
