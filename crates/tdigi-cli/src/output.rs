use super::psk_reporter;
use std::{
    cell::{Cell, RefCell},
    fmt,
    io::{self, Write},
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    thread,
    time::Duration,
};
use tdigi_core::{Cancel, Result, reporter::Reporter};

// A closed diagnostics pipe must not abort capture or hide a valid decode.
macro_rules! diagnostic {
    ($console:expr, $($arg:tt)*) => {{
        $console.diagnostic(format_args!($($arg)*));
    }};
}
pub(super) use diagnostic;

const CANCEL_CHECK: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stream {
    Decoded,
    Diagnostic,
}

struct FinalOutput {
    spots: psk_reporter::Summary,
    session: Vec<u8>,
}

pub(super) struct Console {
    cancel: Cancel,
    lines: SyncSender<(Stream, String)>,
    replies: Receiver<io::Result<()>>,
    pub(super) reporter: Reporter,
    closing: RefCell<Option<FinalOutput>>,
    abandoned: Cell<bool>,
}

impl Console {
    pub(super) fn new() -> io::Result<Self> {
        Self::with_writer(|stream, line| match stream {
            Stream::Decoded => writeln!(io::stdout().lock(), "{line}"),
            Stream::Diagnostic => writeln!(io::stderr().lock(), "{line}"),
        })
    }

    fn with_writer(
        mut write: impl FnMut(Stream, &str) -> io::Result<()> + Send + 'static,
    ) -> io::Result<Self> {
        let (lines, requests) = mpsc::sync_channel::<(Stream, String)>(1);
        let (done, replies) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("console".into())
            .spawn(move || {
                for (stream, line) in requests {
                    if done.send(write(stream, &line)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            cancel: Cancel::new(),
            lines,
            replies,
            reporter: Reporter::default(),
            closing: RefCell::new(None),
            abandoned: Cell::new(false),
        })
    }

    pub(super) fn install_interrupt_handler(&self) -> Result<()> {
        ctrlc::set_handler(psk_reporter::interrupt(
            self.cancel.clone(),
            self.reporter.clone(),
        ))?;
        Ok(())
    }

    pub(super) fn defer_summary(&self, spots: psk_reporter::Summary) {
        self.closing.replace(Some(FinalOutput {
            spots,
            session: Vec::new(),
        }));
    }

    pub(super) fn diagnostics<T>(&self, render: impl FnOnce(&mut Vec<u8>) -> T) -> T {
        let mut lines = Vec::new();
        let result = render(&mut lines);
        if !lines.is_empty() {
            let text = String::from_utf8_lossy(&lines);
            self.diagnostic(format_args!("{}", text.strip_suffix('\n').unwrap_or(&text)));
        }
        result
    }

    pub(super) fn final_lines(&self, render: impl FnOnce(&mut Vec<u8>)) {
        if let Some(output) = self.closing.borrow_mut().as_mut() {
            render(&mut output.session);
        } else {
            self.diagnostics(render);
        }
    }

    pub(super) fn final_message(&self, line: fmt::Arguments<'_>) {
        if let Some(output) = self.closing.borrow_mut().as_mut() {
            let _ = writeln!(output.session, "{line}");
        } else {
            self.diagnostic(line);
        }
    }

    pub(super) fn finish(self) {
        if let Some(output) = self.closing.into_inner() {
            output.spots.write_to(io::stderr(), output.session);
        }
    }

    pub(super) fn session_cancel(&self) -> Cancel {
        // A decoder can stop capture on a later slot. Keep delivering earlier
        // records and the failure to a slow reader until the operator quits.
        self.cancel.child()
    }

    pub(super) fn diagnostic(&self, line: fmt::Arguments<'_>) {
        let _ = self.write(Stream::Diagnostic, line.to_string());
    }

    fn write(&self, stream: Stream, line: String) -> io::Result<()> {
        if self.abandoned.get() {
            return Ok(());
        }
        self.lines
            .try_send((stream, line))
            .map_err(io::Error::other)?;
        // Keep backpressure until cancellation. A blocked OS write cannot be
        // joined or followed by another write, even for a final diagnostic.
        loop {
            match self.replies.recv_timeout(CANCEL_CHECK) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Timeout) if !self.cancel.is_cancelled() => {}
                Err(RecvTimeoutError::Timeout) => {
                    self.abandoned.set(true);
                    return Ok(());
                }
                Err(error) => return Err(io::Error::other(error)),
            }
        }
    }
}

pub(super) struct DecodeOutput<'a> {
    console: &'a Console,
    error: Option<io::Error>,
}

impl<'a> DecodeOutput<'a> {
    pub(super) fn new(console: &'a Console) -> Self {
        Self {
            console,
            error: None,
        }
    }

    pub(super) fn line(&mut self, line: io::Result<String>) {
        // A session can deliver queued records after cancellation.
        if self.error.is_none()
            && let Err(error) = line.and_then(|line| self.console.write(Stream::Decoded, line))
        {
            self.error = Some(error);
            self.console.cancel.cancel();
            let _ = self.console.reporter.configure(None);
        }
    }

    pub(super) fn finish<T>(self, result: Result<T>) -> Result<T> {
        if let Some(error) = self.error
            && error.kind() != io::ErrorKind::BrokenPipe
        {
            return Err(format!("Could not write decoded output: {error}").into());
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_reader_cancels_capture_and_skips_queued_records() {
        let (sent, writes) = mpsc::channel();
        let console = Console::with_writer(move |stream, _| {
            sent.send(stream).unwrap();
            Err(io::ErrorKind::BrokenPipe.into())
        })
        .unwrap();
        let session = console.session_cancel();
        let mut decoded = DecodeOutput::new(&console);
        decoded.line(Ok("record".into()));
        assert!(session.is_cancelled());
        decoded.line(Ok("queued record".into()));
        decoded.finish(Ok(())).unwrap();
        assert_eq!(writes.try_iter().collect::<Vec<_>>(), [Stream::Decoded]);
    }

    #[test]
    fn jsonl_stops_after_a_partial_write_even_with_queued_records() {
        use tdigi_core::{decoder::parse_jt9, session::ReceiveRecord};
        struct ShortWrite(mpsc::Sender<usize>, bool);
        impl Write for ShortWrite {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.send(bytes.len()).unwrap();
                if std::mem::take(&mut self.1) {
                    Ok(1)
                } else {
                    Err(io::Error::other("disk full"))
                }
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (sent, writes) = mpsc::channel();
        let mut writer = ShortWrite(sent, true);
        let console =
            Console::with_writer(move |_, line| writer.write_all(line.as_bytes())).unwrap();
        let session = console.session_cancel();
        let mut decoded = DecodeOutput::new(&console);
        let decode = parse_jt9(
            "000000 -12 -0.2 1500 ~  CQ W1AW FN31\n<DecodeFinished> 0 1 0",
            time::OffsetDateTime::UNIX_EPOCH,
            "ft8",
            14_074_000,
        )
        .unwrap()
        .remove(0);
        let record = ReceiveRecord::Digital(decode);
        let format = crate::RecordFormat {
            jsonl: true,
            ..Default::default()
        };
        let first = format.render(&record, None, false).unwrap();
        let length = first.len();
        decoded.line(Ok(first));
        assert!(session.is_cancelled());
        decoded.line(format.render(&record, None, false));
        let error = decoded.finish(Ok(())).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Could not write decoded output: disk full"
        );
        assert_eq!(writes.try_iter().collect::<Vec<_>>(), [length, length - 1]);
    }

    #[test]
    fn a_blocked_write_waits_for_the_reader_until_cancelled() {
        let bound = Duration::from_secs(2);
        for stream in [Stream::Diagnostic, Stream::Decoded] {
            let (entered, started) = mpsc::sync_channel(1);
            let (release, wait) = mpsc::sync_channel::<()>(1);
            let console = Console::with_writer(move |stream, _| {
                entered.send(stream).unwrap();
                let _ = wait.recv_timeout(bound * 3);
                Ok(())
            })
            .unwrap();
            let cancel = console.cancel.clone();
            let session = console.session_cancel();
            let (finished, done) = mpsc::sync_channel(1);
            thread::spawn(move || {
                let mut decoded = DecodeOutput::new(&console);
                match stream {
                    Stream::Diagnostic => diagnostic!(console, "startup"),
                    Stream::Decoded => decoded.line(Ok("record".into())),
                }
                decoded.line(Ok("queued record".into()));
                diagnostic!(console, "shutdown");
                finished.send(decoded.finish(Ok(()))).unwrap();
            });

            assert_eq!(started.recv_timeout(bound), Ok(stream));
            session.cancel();
            assert!(matches!(
                done.recv_timeout(CANCEL_CHECK * 2),
                Err(RecvTimeoutError::Timeout)
            ));
            cancel.cancel();
            done.recv_timeout(bound).unwrap().unwrap();
            drop(release);
            assert_eq!(
                started.recv_timeout(bound),
                Err(RecvTimeoutError::Disconnected)
            );
        }
    }

    #[test]
    fn responsive_diagnostics_still_report_a_decode_write_error() {
        let (sent, received) = mpsc::sync_channel(1);
        let console = Console::with_writer(move |stream, line| match stream {
            Stream::Decoded => Err(io::Error::other("disk full")),
            Stream::Diagnostic => {
                sent.try_send(line.to_owned()).unwrap();
                Ok(())
            }
        })
        .unwrap();
        let session = console.session_cancel();
        let mut decoded = DecodeOutput::new(&console);
        decoded.line(Ok("record".into()));
        assert!(session.is_cancelled());
        let error = decoded.finish(Ok(())).unwrap_err();
        diagnostic!(console, "tdigi: {error}");
        assert_eq!(
            received.try_recv().unwrap(),
            "tdigi: Could not write decoded output: disk full"
        );
    }
}
