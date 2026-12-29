use std::{
    fs::File,
    io::{self, Write},
    sync::{LazyLock, mpsc},
    thread,
};
use tdigi_core::session::VfoState;

const CAPACITY: usize = 32;

pub(super) fn submit(diagnostic: impl std::fmt::Display) {
    // A full pipe can stall a write forever. Share one detached worker across all sessions.
    static WARNINGS: LazyLock<Warnings> = LazyLock::new(|| Warnings::start(stderr_file));
    WARNINGS.submit(diagnostic);
}

#[derive(Default)]
pub(super) struct ListenLosses {
    underruns: u64,
    xruns: u64,
    iq: u64,
    pcm: u64,
}

impl ListenLosses {
    pub(super) fn observe(&mut self, vfo: &VfoState) {
        let Some(stats) = &vfo.audio_stats else {
            return;
        };
        // Retuning discards stale PCM intentionally. Only report actual
        // starvation or queue pressure, once per changed snapshot.
        if stats.underrun_events > self.underruns
            || stats.device_xruns > self.xruns
            || vfo.monitor_overflows > self.iq
            || vfo.pcm_write_drops > self.pcm
        {
            submit(format_args!(
                "Listen {} Hz: underruns={} missing_frames={} device_xruns={} iq_queue_drops={} pcm_write_drops={} queued={} high_water={} correction_ppm={:.1}",
                stats.rate_hz,
                stats.underrun_events,
                stats.underruns,
                stats.device_xruns,
                vfo.monitor_overflows,
                vfo.pcm_write_drops,
                stats.queued_frames,
                stats.high_water,
                stats.correction_ppm
            ));
        }
        self.underruns = stats.underrun_events;
        self.xruns = stats.device_xruns;
        self.iq = vfo.monitor_overflows;
        self.pcm = vfo.pcm_write_drops;
    }
}

fn stderr_file() -> io::Result<File> {
    // A blocked write must not hold Rust's global stderr lock.
    let stderr = io::stderr();
    #[cfg(unix)]
    let handle = std::os::fd::AsFd::as_fd(&stderr);
    #[cfg(windows)]
    let handle = std::os::windows::io::AsHandle::as_handle(&stderr);
    handle.try_clone_to_owned().map(File::from)
}

struct Warnings(mpsc::SyncSender<String>);

impl Warnings {
    fn start<W: Write>(open: impl FnOnce() -> io::Result<W> + Send + 'static) -> Self {
        let (tx, rx) = mpsc::sync_channel(CAPACITY);
        // Failed startup or a missing console just leaves the sender disconnected.
        let _ = thread::Builder::new()
            .name("session-warnings".into())
            .spawn(move || {
                if let Ok(mut output) = open() {
                    for diagnostic in rx {
                        let _ = writeln!(output, "warning: {diagnostic}");
                    }
                }
            });
        Self(tx)
    }

    fn submit(&self, diagnostic: impl std::fmt::Display) {
        let _ = self.0.try_send(diagnostic.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tdigi_core::session::Diagnostic;

    fn diagnostic(index: usize) -> Diagnostic {
        Diagnostic::ChecksumRejected {
            slice: "js8".into(),
            utc: time::OffsetDateTime::UNIX_EPOCH,
            df_hz: index as u32,
        }
    }

    #[test]
    fn opening_warning_output_does_not_wait_for_the_global_stderr_lock() {
        let guard = io::stderr().lock();
        let (done, finished) = mpsc::channel();
        let worker = thread::spawn(move || {
            // A windowless process may have no stderr to duplicate.
            drop(stderr_file());
            done.send(()).unwrap();
        });
        let result = finished.recv_timeout(Duration::from_secs(5));
        drop(guard);
        worker.join().unwrap();
        result.unwrap();
    }

    struct StalledWriter {
        entered: mpsc::Sender<()>,
        resume: Option<mpsc::Receiver<()>>,
        output: io::PipeWriter,
    }

    impl Write for StalledWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if let Some(resume) = self.resume.take() {
                self.entered.send(()).unwrap();
                resume.recv().unwrap();
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.output.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.output.flush()
        }
    }

    #[test]
    fn stalled_writer_drops_overflow_and_recovers_after_write_error() {
        let (reader, output) = io::pipe().unwrap();
        let (entered, blocked) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let producer = thread::spawn(move || {
            let warnings = Warnings::start(move || {
                Ok(StalledWriter {
                    entered,
                    resume: Some(resume),
                    output,
                })
            });
            warnings.submit(diagnostic(0));
            blocked.recv().unwrap();
            for index in 1..=CAPACITY + 1 {
                warnings.submit(diagnostic(index));
            }
            drop(warnings);
            done.send(()).unwrap();
        });
        let result = finished.recv_timeout(Duration::from_secs(5));
        let _ = release.send(());
        result.unwrap();
        producer.join().unwrap();
        let expected: String = (1..=CAPACITY)
            .map(|index| format!("warning: {}\n", diagnostic(index)))
            .collect();
        assert_eq!(io::read_to_string(reader).unwrap(), expected);
    }
}
