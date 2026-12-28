use super::INVALID;
use crate::Result;
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};

const TIMEOUT: &str = "flrig timed out. Check the connection.";
const LIMIT: usize = 16 * 1024;

fn transport(error: io::Error) -> crate::Error {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => TIMEOUT.into(),
        _ => "Connection failed. Check the flrig address and port.".into(),
    }
}

fn response_size(bytes: &[u8]) -> Result<Option<(usize, usize)>> {
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut reply = httparse::Response::new(&mut headers);
    let httparse::Status::Complete(start) = reply.parse(bytes).map_err(|_| INVALID)? else {
        return Ok(None);
    };
    if reply.code != Some(200) {
        return Err("flrig HTTP request failed. Check the XML-RPC port.".into());
    }
    let mut length = None;
    for header in reply.headers.iter() {
        if header.name.eq_ignore_ascii_case("Transfer-Encoding") {
            return Err(INVALID.into());
        }
        if header.name.eq_ignore_ascii_case("Content-Length") {
            if length.is_some() {
                return Err(INVALID.into());
            }
            length = std::str::from_utf8(header.value)
                .ok()
                .and_then(|s| s.parse::<usize>().ok());
            if length.is_none() {
                return Err(INVALID.into());
            }
        }
    }
    let end = start
        .checked_add(length.ok_or(INVALID)?)
        .filter(|end| *end <= LIMIT)
        .ok_or(INVALID)?;
    Ok(Some((start, end)))
}

fn parse(body: &[u8], method: &str) -> Result<String> {
    let doc = roxmltree::Document::parse(std::str::from_utf8(body).map_err(|_| INVALID)?)
        .map_err(|_| INVALID)?;
    let mut node = doc.root_element();
    if !node.has_tag_name("methodResponse") {
        return Err(INVALID.into());
    }
    if node.children().any(|n| n.has_tag_name("fault")) {
        return Err("flrig rejected the XML-RPC command.".into());
    }
    for tag in ["params", "param", "value"] {
        if node
            .children()
            .any(|n| n.is_text() && !n.text().unwrap_or_default().trim().is_empty())
        {
            return Err(INVALID.into());
        }
        let mut children = node.children().filter(|n| n.is_element());
        node = children
            .next()
            .filter(|n| n.has_tag_name(tag))
            .ok_or(INVALID)?;
        if children.next().is_some() {
            return Err(INVALID.into());
        }
    }
    if let Some(scalar) = node.first_element_child() {
        let tag = scalar.tag_name().name();
        let valid_type = match method {
            "get_xcvr" | "get_mode" => tag == "string",
            "get_vfo" => matches!(tag, "string" | "int" | "i4" | "double"),
            "get_split" | "get_ptt" => matches!(tag, "string" | "int" | "i4" | "boolean"),
            _ => {
                matches!(tag, "string" | "int" | "i4" | "boolean")
                    || (tag == "nil" && !scalar.has_children())
            }
        };
        if !valid_type
            || scalar.next_sibling_element().is_some()
            || scalar.first_element_child().is_some()
            || node
                .children()
                .any(|n| n.is_text() && !n.text().unwrap_or_default().trim().is_empty())
        {
            return Err(INVALID.into());
        }
        node = scalar;
    }
    if node.children().any(|n| !n.is_text()) || node.children().count() > 1 {
        return Err(INVALID.into());
    }
    Ok(node.text().unwrap_or_default().trim().to_owned())
}

pub(super) struct Rpc<'a> {
    pub address: SocketAddr,
    pub deadline: Instant,
    pub cancel: Option<&'a crate::Cancel>,
}

impl Rpc<'_> {
    fn remaining(&self) -> Result<Duration> {
        if self.cancel.is_some_and(crate::Cancel::is_cancelled) {
            return Err(crate::Cancelled.into());
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(TIMEOUT.into())
    }

    // flrig's xmlrpcpp sends Content-Length even on persistent connections.
    // One socket per call keeps a late reply from acknowledging another command.
    pub fn call(&self, method: &str, argument: Option<&str>) -> Result<String> {
        self.call_checked(method, argument, || Ok(()))
    }

    pub fn call_checked(
        &self,
        method: &str,
        argument: Option<&str>,
        check: impl Fn() -> Result<()>,
    ) -> Result<String> {
        let params = argument
            .map(|arg| format!("<params><param><value>{arg}</value></param></params>"))
            .unwrap_or_else(|| "<params></params>".into());
        let xml = format!(
            "<?xml version=\"1.0\"?><methodCall><methodName>rig.{method}</methodName>{params}</methodCall>"
        );
        let request = format!(
            "POST /RPC2 HTTP/1.1\r\nHost: {}\r\nContent-Type: text/xml\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{xml}",
            self.address,
            xml.len()
        );
        let mut socket =
            TcpStream::connect_timeout(&self.address, self.remaining()?).map_err(transport)?;
        let mut pending = request.as_bytes();
        while !pending.is_empty() {
            socket
                .set_write_timeout(Some(self.remaining()?))
                .map_err(transport)?;
            check()?;
            let count = socket.write(pending).map_err(transport)?;
            if count == 0 {
                return Err(INVALID.into());
            }
            pending = &pending[count..];
        }
        let mut buffer = [0; LIMIT];
        let mut used = 0;
        let mut frame = None;
        loop {
            let mut wait = self.remaining()?;
            if self.cancel.is_some() {
                wait = wait.min(Duration::from_millis(50));
            }
            socket.set_read_timeout(Some(wait)).map_err(transport)?;
            let count = match socket.read(&mut buffer[used..]) {
                Ok(count) => count,
                Err(error)
                    if self.cancel.is_some()
                        && matches!(
                            error.kind(),
                            io::ErrorKind::TimedOut
                                | io::ErrorKind::WouldBlock
                                | io::ErrorKind::Interrupted
                        ) =>
                {
                    continue;
                }
                Err(error) => return Err(transport(error)),
            };
            if count == 0 {
                return Err(INVALID.into());
            }
            used += count;
            if frame.is_none() {
                frame = response_size(&buffer[..used])?;
            }
            if let Some((start, end)) = frame
                && used >= end
            {
                let value = parse(&buffer[start..end], method)?;
                self.remaining()?;
                return Ok(value);
            }
        }
    }
}
