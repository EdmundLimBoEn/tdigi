use crate::{
    Cancel, Cancelled, Result, decoder_process::ProcessTree, slice::AUDIO_RATE_HZ, slot::Slot,
};
use std::{
    env, fmt, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

const STDOUT_LIMIT: usize = 128 * 1024;
const STDERR_LIMIT: usize = 8 * 1024;
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(250);
const PIPE_DRAIN_ERROR: &str = "decoder output pipes did not close after process tree termination";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Mode {
    Ft8,
    Ft4,
    Cw,
    Rtty,
    Psk31,
    Olivia,
    #[serde(rename = "OLIVIA16")]
    Olivia16,
    #[serde(rename = "OLIVIA8_250")]
    Olivia8Narrow,
    #[serde(rename = "OLIVIA32")]
    Olivia32,
    #[serde(rename = "JS8Call", alias = "JS8")]
    Js8,
    #[serde(rename = "JS8Fast")]
    Js8Fast,
    #[serde(rename = "JS8Turbo")]
    Js8Turbo,
    #[serde(rename = "JS8Slow")]
    Js8Slow,
}

impl Mode {
    pub const fn decoder_name(self) -> &'static str {
        match self {
            Self::Ft8 | Self::Ft4 => "jt9",
            Self::Cw => "cw",
            Self::Rtty => "rtty",
            Self::Psk31 => "psk31",
            Self::Olivia | Self::Olivia16 | Self::Olivia8Narrow | Self::Olivia32 => "olivia",
            Self::Js8 | Self::Js8Fast | Self::Js8Turbo | Self::Js8Slow => "js8call",
        }
    }

    /// Zero for a streaming mode without a UTC slot period.
    pub const fn period_nanos(self) -> i128 {
        match self {
            Self::Ft8 => 15_000_000_000,
            Self::Ft4 => 7_500_000_000,
            Self::Cw
            | Self::Rtty
            | Self::Psk31
            | Self::Olivia
            | Self::Olivia16
            | Self::Olivia8Narrow
            | Self::Olivia32 => 0,
            Self::Js8 => 15_000_000_000,
            Self::Js8Fast => 10_000_000_000,
            Self::Js8Turbo => 6_000_000_000,
            Self::Js8Slow => 30_000_000_000,
        }
    }

    pub const fn frames_per_slot(self) -> usize {
        (self.period_nanos() * AUDIO_RATE_HZ as i128 / 1_000_000_000) as usize
    }

    pub const fn js8_speed(self) -> Option<(char, u8)> {
        match self {
            Self::Js8 => Some(('A', 0)),
            Self::Js8Fast => Some(('B', 1)),
            Self::Js8Turbo => Some(('C', 2)),
            Self::Js8Slow => Some(('E', 4)),
            _ => None,
        }
    }

    pub const fn profile(self) -> Option<&'static str> {
        match self {
            Self::Js8 => Some("Normal"),
            Self::Js8Fast => Some("Fast"),
            Self::Js8Turbo => Some("Turbo"),
            Self::Js8Slow => Some("Slow"),
            Self::Rtty => Some("45.45 baud"),
            Self::Psk31 => Some("31.25 baud"),
            Self::Olivia => Some("8/500"),
            Self::Olivia16 => Some("16/500"),
            Self::Olivia8Narrow => Some("8/250"),
            Self::Olivia32 => Some("32/1000"),
            _ => None,
        }
    }

    pub const fn is_jt9(self) -> bool {
        matches!(self, Self::Ft8 | Self::Ft4)
    }

    const fn jt9_flag(self) -> &'static str {
        match self {
            Self::Ft8 => "-8",
            Self::Ft4 => "-5",
            _ => unreachable!(),
        }
    }

    // jt9's CLI accepts integer seconds; FT4 itself uses a 7.5 s frame.
    const fn jt9_period(self) -> &'static str {
        match self {
            Self::Ft8 => "15",
            Self::Ft4 => "7",
            _ => unreachable!(),
        }
    }

    const fn jt9_marker(self) -> &'static str {
        match self {
            Self::Ft8 => " ~  ",
            Self::Ft4 => " +  ",
            _ => unreachable!(),
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ft8 => "FT8",
            Self::Ft4 => "FT4",
            Self::Cw => "CW",
            Self::Rtty => "RTTY",
            Self::Psk31 => "PSK31",
            Self::Olivia | Self::Olivia16 | Self::Olivia8Narrow | Self::Olivia32 => "Olivia",
            _ => "JS8Call",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Provenance {
    Replay,
    Live,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decode {
    pub lower_sideband: bool,
    pub slot_utc: OffsetDateTime,
    pub snr_db: i32,
    pub dt_s: f64,
    pub df_hz: u32,
    pub mode: Mode,
    pub message: String,
    pub slice: String,
    pub dial_hz: i64,
    pub low_confidence: bool,
    pub off_air: Option<bool>,
    pub provenance: Provenance,
    pub js8: Option<crate::js8::Js8Metadata>,
}

impl Decode {
    pub fn rf_offset_hz(&self) -> i64 {
        if self.lower_sideband {
            -i64::from(self.df_hz)
        } else {
            i64::from(self.df_hz)
        }
    }
}

pub(crate) fn checked_slot_utc(slot: OffsetDateTime) -> Result<OffsetDateTime> {
    // RFC 3339 requires four year digits even when the time library supports more.
    slot.checked_to_offset(UtcOffset::UTC)
        .filter(|utc| (0..=9999).contains(&utc.year()))
        .ok_or_else(|| "Decoder slots require a UTC year from 0000 through 9999.".into())
}

impl fmt::Display for Decode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Callers can construct a Decode with a timestamp outside the decoder's range.
        let timestamp = checked_slot_utc(self.slot_utc)
            .unwrap_or(self.slot_utc)
            .format(&Rfc3339)
            .unwrap_or_else(|_| self.slot_utc.to_string());
        write!(
            f,
            "{timestamp} {:+} {:+.1} {} {} {}",
            self.snr_db,
            self.dt_s,
            self.rf_offset_hz(),
            self.mode,
            self.message
        )
    }
}

pub(crate) fn validate_wav_offsets<'a>(
    records: impl IntoIterator<Item = &'a Decode>,
) -> Result<()> {
    // A signal with nonzero bandwidth cannot start at the mono WAV's Nyquist frequency.
    const NYQUIST_HZ: u32 = AUDIO_RATE_HZ / 2;
    for record in records {
        if record.df_hz >= NYQUIST_HZ {
            return Err(format!(
                "{} decoder reported an audio offset of {} Hz (must be below {NYQUIST_HZ} Hz)",
                record.mode, record.df_hz
            )
            .into());
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Depth {
    Fast,
    #[default]
    Normal,
    Deep,
}

impl Depth {
    const fn argument(self) -> &'static str {
        match self {
            Self::Fast => "1",
            Self::Normal => "2",
            Self::Deep => "3",
        }
    }
}

pub struct Jt9Backend {
    pub(crate) callsigns: crate::callsigns::Callsigns,
    executable: PathBuf,
    workdir: TempDir,
    slice: String,
    dial_hz: i64,
    timeout: Duration,
    mode: Mode,
    depth: Depth,
}

impl Jt9Backend {
    /// Run --help on the executable this backend would select, without
    /// falling through to a different PATH entry if that launch fails.
    pub fn check_launch(path: &Path, cancel: &Cancel) -> Result<PathBuf> {
        let selected = resolve_executable(path)?;
        launch_probe(&selected, cancel).map_err(|error| -> crate::Error {
            if error.is::<crate::Cancelled>() {
                return error;
            }
            format!(
                "jt9 at '{}' failed its launch check: {error}",
                selected.display()
            )
            .into()
        })?;
        Ok(selected)
    }

    pub fn new(path: &Path, slice: String, dial_hz: i64) -> Result<Self> {
        Self::with_mode(path, slice, dial_hz, Mode::Ft8)
    }

    pub fn with_mode(path: &Path, slice: String, dial_hz: i64, mode: Mode) -> Result<Self> {
        Self::with_depth(path, slice, dial_hz, mode, Depth::Normal)
    }

    pub fn with_depth(
        path: &Path,
        slice: String,
        dial_hz: i64,
        mode: Mode,
        depth: Depth,
    ) -> Result<Self> {
        if !mode.is_jt9() {
            return Err("not a jt9 mode".into());
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix("tdigi-jt9-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        Ok(Self {
            callsigns: Default::default(),
            executable: resolve_executable(path)?,
            workdir: builder.tempdir()?,
            slice,
            dial_hz,
            timeout: Duration::from_secs(30),
            mode,
            depth,
        })
    }

    #[cfg(all(test, unix))]
    pub(crate) fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    pub fn decode_slot(&mut self, slot: Slot, cancel: &Cancel) -> Result<Vec<Decode>> {
        if cancel.is_cancelled() {
            return Err("decoder cancelled".into());
        }
        if slot.pcm.len() != self.mode.frames_per_slot() {
            return Err(
                format!("jt9 requires exactly one complete {} audio slot", self.mode).into(),
            );
        }
        let utc = checked_slot_utc(slot.utc)?;
        if utc
            .unix_timestamp_nanos()
            .rem_euclid(self.mode.period_nanos())
            != 0
        {
            return Err("jt9 requires a UTC slot boundary".into());
        }
        let basename = utc.format(time::macros::format_description!(
            "[year repr:last_two][month][day]_[hour][minute][second].wav"
        ))?;
        let wav = self.workdir.path().join(&basename);
        let result = self
            .write_and_decode(&wav, &basename, &slot, cancel)
            .and_then(|stdout| {
                let (mut records, bits) =
                    parse_jt9_wav(&stdout, utc, &self.slice, self.dial_hz, self.mode)?;
                self.callsigns
                    .process(&mut records, bits, &slot.pcm, cancel);
                Ok(records)
            });
        let cleanup = fs::remove_file(&wav);
        match result {
            Err(error) => Err(error),
            Ok(records) => {
                cleanup?;
                Ok(records)
            }
        }
    }

    fn write_and_decode(
        &self,
        path: &Path,
        basename: &str,
        slot: &Slot,
        cancel: &Cancel,
    ) -> Result<String> {
        let mut writer = hound::WavWriter::create(
            path,
            hound::WavSpec {
                channels: 1,
                sample_rate: AUDIO_RATE_HZ,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for &sample in &slot.pcm {
            writer.write_sample(sample)?;
        }
        writer.finalize()?;
        self.invoke(basename, cancel)
    }

    fn invoke(&self, basename: &str, cancel: &Cancel) -> Result<String> {
        if cancel.is_cancelled() {
            return Err("decoder cancelled".into());
        }
        let mut command = Command::new(&self.executable);
        command
            .current_dir(self.workdir.path())
            .env("TDIGI_PAYLOAD77", "1")
            .args([
                self.mode.jt9_flag(),
                "-p",
                self.mode.jt9_period(),
                "-m",
                "1",
                "-d",
                self.depth.argument(),
                "-w",
                "0",
                "-a",
                ".",
                "-t",
                ".",
                basename,
            ])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        run_decoder(command, &self.executable, self.timeout, cancel)
    }
}

fn parse_jt9_wav(
    stdout: &str,
    slot_utc: OffsetDateTime,
    slice: &str,
    dial_hz: i64,
    mode: Mode,
) -> Result<(Vec<Decode>, Vec<Option<u128>>)> {
    let (records, bits) = parse_rows(stdout, slot_utc, slice, dial_hz, mode)?;
    validate_wav_offsets(&records)?;
    Ok((records, bits))
}

pub(crate) fn run_decoder(
    mut command: Command,
    executable: &Path,
    timeout: Duration,
    cancel: &Cancel,
) -> Result<String> {
    command
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "linux")]
    isolate_host_decoder(&mut command, executable);
    let (child, tree) = ProcessTree::spawn(&mut command)
        .map_err(|error| format!("could not start {}: {error}", executable.display()))?;
    collect_decoder(child, tree, timeout, cancel)
}

fn collect_decoder(
    mut child: Child,
    mut tree: ProcessTree,
    timeout: Duration,
    cancel: &Cancel,
) -> Result<String> {
    #[cfg(unix)]
    let mut pipes = DecoderPipes::default();
    #[cfg(windows)]
    let (stdout_reader, stderr_reader) = {
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        (
            thread::spawn(move || read_bounded(stdout, STDOUT_LIMIT)),
            thread::spawn(move || read_bounded(stderr, STDERR_LIMIT)),
        )
    };
    let start = Instant::now();
    let completion: Result<()> = loop {
        match tree.has_exited(&mut child) {
            Ok(true) => break Ok(()),
            Err(error) => break Err(error.into()),
            Ok(false) => {}
        }
        if cancel.is_cancelled() {
            break Err("decoder cancelled".into());
        }
        if start.elapsed() >= timeout {
            break Err(format!("decoder timed out after {:?}", timeout).into());
        }
        #[cfg(unix)]
        if let Err(error) = pipes.poll(&mut child, false) {
            break Err(error);
        }
        #[cfg(windows)]
        thread::sleep(Duration::from_millis(10));
    };
    if tree.reaped() {
        // Any PID-based kill or wait could now hit an unrelated process.
        return Err(
            "decoder was reaped outside TDIGI (SIGCHLD ignored after spawn); exit status lost"
                .into(),
        );
    }
    // Even a normally exited wrapper can leave children holding the pipes.
    let terminated = tree.terminate();
    if completion.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let deadline = Instant::now() + PIPE_DRAIN_GRACE;
    #[cfg(windows)]
    while !(stdout_reader.is_finished() && stderr_reader.is_finished()) && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(5));
    }
    completion?;
    terminated?;
    #[cfg(unix)]
    let (stdout, stderr) = {
        while child.stdout.is_some() || child.stderr.is_some() {
            pipes.poll(&mut child, Instant::now() >= deadline)?;
        }
        (pipes.stdout, pipes.stderr)
    };
    #[cfg(windows)]
    let (stdout, stderr) = {
        if !(stdout_reader.is_finished() && stderr_reader.is_finished()) {
            return Err(PIPE_DRAIN_ERROR.into());
        }
        let stdout = stdout_reader
            .join()
            .map_err(|_| "decoder stdout reader panicked")??;
        let stderr = stderr_reader
            .join()
            .map_err(|_| "decoder stderr reader panicked")??;
        (stdout, stderr)
    };
    if !status.success() {
        return Err(format!(
            "decoder exited with {status}: {}{}",
            String::from_utf8_lossy(&stderr.bytes),
            if stderr.truncated { " [truncated]" } else { "" }
        )
        .into());
    }
    if stdout.truncated {
        return Err("decoder stdout exceeded its limit".into());
    }
    Ok(String::from_utf8(stdout.bytes)?)
}

#[cfg(target_os = "linux")]
pub(crate) fn isolate_host_decoder(command: &mut Command, executable: &Path) {
    let Some(root) = env::var_os("APPDIR").and_then(|path| fs::canonicalize(path).ok()) else {
        return;
    };
    let bundled = root.join("usr/lib/TDIGI/decoders/ws/jt9");
    let private = bundled
        .canonicalize()
        .is_ok_and(|path| path == executable && path.starts_with(&root));
    for key in [
        "PATH",
        "LD_LIBRARY_PATH",
        "QT_PLUGIN_PATH",
        "QT_QPA_PLATFORM_PLUGIN_PATH",
        "QML2_IMPORT_PATH",
        "QML_IMPORT_PATH",
        "GIO_EXTRA_MODULES",
        "GTK_PATH",
        "GTK_MODULES",
        "GI_TYPELIB_PATH",
        "PYTHONPATH",
        "PERLLIB",
        "PERL5LIB",
        "GST_PLUGIN_SYSTEM_PATH",
        "GST_PLUGIN_SYSTEM_PATH_1_0",
        "GST_PLUGIN_PATH",
        "GST_PLUGIN_PATH_1_0",
        "XDG_DATA_DIRS",
        "XDG_CONFIG_DIRS",
    ] {
        if private && key != "PATH" {
            command.env_remove(key);
        } else if let Some(value) = env::var_os(key) {
            let paths = host_paths(&root, &value);
            if paths.is_empty() {
                command.env_remove(key);
            } else if let Ok(value) = env::join_paths(paths) {
                command.env(key, value);
            }
        }
    }
    // Single-path values (including generated GTK/GIO caches) are not lists.
    for key in [
        "GIO_MODULE_DIR",
        "GDK_PIXBUF_MODULEDIR",
        "GDK_PIXBUF_MODULE_FILE",
        "GTK_IM_MODULE_FILE",
        "GTK_EXE_PREFIX",
        "GTK_DATA_PREFIX",
        "GSETTINGS_SCHEMA_DIR",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "PYTHONUSERBASE",
        "GST_REGISTRY",
        "GST_REGISTRY_1_0",
        "GST_PLUGIN_SCANNER",
        "GST_PLUGIN_SCANNER_1_0",
    ] {
        if private || env::var_os(key).is_some_and(|path| inside_appdir(&root, Path::new(&path))) {
            command.env_remove(key);
        }
    }
    // PYTHONHOME can be either a prefix or a prefix:exec_prefix pair.
    // Removing just one half changes the interpretation of the remaining path.
    if private
        || env::var_os("PYTHONHOME")
            .is_some_and(|value| env::split_paths(&value).any(|path| inside_appdir(&root, &path)))
    {
        command.env_remove("PYTHONHOME");
    }
    if private {
        command.env("LD_LIBRARY_PATH", bundled.parent().unwrap().join("lib"));
        command.env_remove("LD_PRELOAD");
        command.env_remove("QT_QPA_PLATFORM");
    } else if let Some(value) = env::var_os("LD_PRELOAD") {
        // The loader accepts both colon- and whitespace-separated objects.
        let value = value.to_string_lossy();
        let paths = value
            .split(|c: char| c == ':' || c.is_ascii_whitespace())
            .filter(|entry| !entry.is_empty() && !inside_appdir(&root, Path::new(entry)))
            .collect::<Vec<_>>();
        if paths.is_empty() {
            command.env_remove("LD_PRELOAD");
        } else {
            command.env("LD_PRELOAD", paths.join(":"));
        }
    }
}

#[cfg(target_os = "linux")]
fn inside_appdir(root: &Path, path: &Path) -> bool {
    // Resolve existing ancestors too: an injected symlink may lead to an absent subdir.
    if path
        .ancestors()
        .find_map(|ancestor| fs::canonicalize(ancestor).ok())
        .is_some_and(|ancestor| ancestor.starts_with(root))
    {
        return true;
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized.starts_with(root)
}

#[cfg(target_os = "linux")]
fn host_paths(root: &Path, value: &std::ffi::OsStr) -> Vec<PathBuf> {
    env::split_paths(value)
        .filter(|path| !path.as_os_str().is_empty() && !inside_appdir(root, path))
        .collect()
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn appimage_paths_exclude_gui_and_empty_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("AppDir");
    fs::create_dir(&root).unwrap();
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    let external = dir.path().join("AppDir-other");
    let absent = root.join("usr/lib/absent");
    let inputs = [
        PathBuf::new(),
        alias.clone(),
        alias.join("not-present"),
        absent,
        root.join("usr/../lib"),
        external.clone(),
    ];
    assert_eq!(
        host_paths(&root, &env::join_paths(inputs).unwrap()),
        vec![external]
    );
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn appimage_fallback_child_uses_host_modules() {
    // A separate test process prevents environment changes from affecting
    // other concurrently running tests.
    if env::var_os("TDIGI_TEST_FALLBACK_CHILD").is_some() {
        let backend = Jt9Backend::new(
            Path::new(&env::var_os("TDIGI_TEST_FALLBACK_CHILD").unwrap()),
            "test".into(),
            0,
        )
        .unwrap();
        assert_eq!(
            backend
                .invoke("unused.wav", &Cancel::default())
                .unwrap()
                .trim(),
            "host-only"
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("AppDir");
    fs::create_dir(&root).unwrap();
    let gui = root.join("usr/lib");
    let host = dir.path().join("host");
    let fallback = dir.path().join("jt9");
    crate::test_script::write(
        &fallback,
        format!(
            r#"#!/bin/sh
set -eu
test "$GTK_PATH" = "{host}"
test "$XDG_DATA_DIRS" = "{host}"
test "$GI_TYPELIB_PATH" = "{host}"
test "$QT_PLUGIN_PATH" = "{host}"
test "$PYTHONPATH" = "{host}"
test "$PERLLIB" = "{host}"
test "$PERL5LIB" = "{host}"
test "$GST_PLUGIN_SYSTEM_PATH" = "{host}"
test "$GST_PLUGIN_SYSTEM_PATH_1_0" = "{host}"
test "$GST_PLUGIN_PATH" = "{host}"
test "$GST_PLUGIN_PATH_1_0" = "{host}"
test -z "${{PYTHONHOME+x}}"
test -z "${{GIO_MODULE_DIR+x}}"
test -z "${{GDK_PIXBUF_MODULE_FILE+x}}"
test -z "${{GSETTINGS_SCHEMA_DIR+x}}"
echo host-only
"#,
            host = host.display()
        ),
    );
    let mixed = env::join_paths([&gui, &host]).unwrap();
    let result = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "decoder::appimage_fallback_child_uses_host_modules",
            "--nocapture",
        ])
        .env("TDIGI_TEST_FALLBACK_CHILD", &fallback)
        .env("APPDIR", &root)
        .env("GTK_PATH", &mixed)
        .env("XDG_DATA_DIRS", &mixed)
        .env("GI_TYPELIB_PATH", &mixed)
        .env("QT_PLUGIN_PATH", &mixed)
        .env("PYTHONHOME", &mixed)
        .env("PYTHONPATH", &mixed)
        .env("PERLLIB", &mixed)
        .env("PERL5LIB", &mixed)
        .env("GST_PLUGIN_SYSTEM_PATH", &mixed)
        .env("GST_PLUGIN_SYSTEM_PATH_1_0", &mixed)
        .env("GST_PLUGIN_PATH", &mixed)
        .env("GST_PLUGIN_PATH_1_0", &mixed)
        .env("GIO_MODULE_DIR", &gui)
        .env("GDK_PIXBUF_MODULE_FILE", gui.join("loaders.cache"))
        .env("GSETTINGS_SCHEMA_DIR", &gui)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stdout).contains("1 passed"),
        "{result:?}"
    );
}

#[derive(Default)]
struct PipeOutput {
    bytes: Vec<u8>,
    truncated: bool,
}

impl PipeOutput {
    fn read_chunk(&mut self, pipe: &mut Option<impl Read>, limit: usize) -> std::io::Result<()> {
        #[cfg(unix)]
        use std::io::ErrorKind::{Interrupted, WouldBlock};

        let Some(reader) = pipe else { return Ok(()) };
        let mut buf = [0u8; 4096];
        let count = match reader.read(&mut buf) {
            #[cfg(unix)]
            Err(error) if matches!(error.kind(), Interrupted | WouldBlock) => return Ok(()),
            result => result?,
        };
        if count == 0 {
            *pipe = None;
            return Ok(());
        }
        let keep = count.min(limit - self.bytes.len());
        self.bytes.extend_from_slice(&buf[..keep]);
        self.truncated |= keep < count;
        Ok(())
    }
}

#[cfg(unix)]
#[derive(Default)]
struct DecoderPipes {
    stdout: PipeOutput,
    stderr: PipeOutput,
    nonblocking: bool,
}

#[cfg(unix)]
impl DecoderPipes {
    fn poll(&mut self, child: &mut Child, expired: bool) -> Result<()> {
        use std::os::fd::AsRawFd;

        let mut pipes = [
            child.stdout.as_ref().map(AsRawFd::as_raw_fd),
            child.stderr.as_ref().map(AsRawFd::as_raw_fd),
        ]
        .map(|fd| libc::pollfd {
            fd: fd.unwrap_or(-1),
            events: libc::POLLIN,
            revents: 0,
        });
        if !self.nonblocking {
            for pipe in pipes.iter().filter(|pipe| pipe.fd >= 0) {
                // SAFETY: child owns these read ends. Stale readiness must never block a read.
                let flags = unsafe { libc::fcntl(pipe.fd, libc::F_GETFL) };
                if flags == -1
                    || unsafe { libc::fcntl(pipe.fd, libc::F_SETFL, flags | libc::O_NONBLOCK) }
                        == -1
                {
                    return Err(std::io::Error::last_os_error().into());
                }
            }
            self.nonblocking = true;
        }
        let wait_ms = if expired { 0 } else { 10 };
        // SAFETY: child owns both read ends. poll ignores negative descriptors after EOF.
        if unsafe { libc::poll(pipes.as_mut_ptr(), pipes.len() as _, wait_ms) } < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                return Ok(());
            }
            return Err(error.into());
        }
        // POLLHUP can accompany unread bytes. Once all writers are gone, drain those
        // bytes even if we were descheduled past the deadline.
        if expired
            && pipes
                .iter()
                .any(|p| p.fd >= 0 && p.revents & libc::POLLHUP == 0)
        {
            return Err(PIPE_DRAIN_ERROR.into());
        }
        // One read per ready pipe keeps cancellation responsive even under continuous output.
        if pipes[0].revents != 0 {
            self.stdout.read_chunk(&mut child.stdout, STDOUT_LIMIT)?;
        }
        if pipes[1].revents != 0 {
            self.stderr.read_chunk(&mut child.stderr, STDERR_LIMIT)?;
        }
        Ok(())
    }
}

#[cfg(any(windows, test))]
fn read_bounded(reader: impl Read, limit: usize) -> std::io::Result<PipeOutput> {
    let mut output = PipeOutput::default();
    let mut reader = Some(reader);
    while reader.is_some() {
        output.read_chunk(&mut reader, limit)?;
    }
    Ok(output)
}

#[cfg(unix)]
fn check_execute_access(path: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: path is a live, NUL-terminated pathname. Use the same credentials as exec.
    if unsafe { libc::faccessat(libc::AT_FDCWD, path.as_ptr(), libc::X_OK, libc::AT_EACCESS) } == 0
    {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn check_execute_access(path: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
    // Let the loader validate the image and access rights without running decoder code.
    let mut child = Command::new(path)
        .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
        .spawn()?;
    child.kill()?;
    child.wait()?;
    Ok(())
}

/// Verify a discovery candidate can actually launch before changing receiver state.
pub fn probe_executable(path: &Path) -> Result<PathBuf> {
    probe_executable_cancellable(path, &Cancel::new())
}

/// Stop searching and reap any running launch probe on cancellation.
pub fn probe_executable_cancellable(path: &Path, cancel: &Cancel) -> Result<PathBuf> {
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    resolve_with("jt9", path, |candidate| {
        check_execute_access(candidate)?;
        launch_probe(candidate, cancel)
    })
}

fn launch_probe(executable: &Path, cancel: &Cancel) -> Result<()> {
    if cancel.is_cancelled() {
        return Err(crate::Cancelled.into());
    }
    let workdir = tempfile::tempdir()?;
    let mut command = Command::new(executable);
    command
        .arg("--help")
        .current_dir(workdir.path())
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "linux")]
    isolate_host_decoder(&mut command, executable);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    let (mut child, mut tree) = ProcessTree::spawn(&mut command)?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let completion: Result<()> = loop {
        match tree.has_exited(&mut child) {
            Ok(_) if cancel.is_cancelled() => break Err(Cancelled.into()),
            Ok(true) => break Ok(()),
            Ok(false) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(false) => break Err("jt9 launch probe timed out".into()),
            Err(error) => break Err(error.into()),
        }
    };
    if tree.reaped() {
        return Err("jt9 launch probe was reaped outside TDIGI".into());
    }
    let terminated = tree.terminate();
    if completion.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    completion?;
    terminated?;
    if !status.success() {
        return Err(format!("jt9 launch probe exited with {status}").into());
    }
    Ok(())
}

pub fn resolve_executable(path: &Path) -> Result<PathBuf> {
    resolve_named_executable("jt9", path)
}

pub(crate) fn resolve_named_executable(name: &str, path: &Path) -> Result<PathBuf> {
    resolve_with(name, path, |candidate| Ok(check_execute_access(candidate)?))
}

fn resolve_with(name: &str, path: &Path, check: impl Fn(&Path) -> Result<()>) -> Result<PathBuf> {
    let is_basename = path.file_name() == Some(path.as_os_str());
    let roots = if is_basename {
        env::var_os("PATH")
            .map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
            .unwrap_or_default()
    } else {
        vec![PathBuf::new()]
    };
    let mut last_error = None;
    for root in roots {
        let candidate = root.join(path);
        #[cfg(windows)]
        let candidates = [
            Some(candidate.clone()),
            candidate
                .extension()
                .is_none()
                .then(|| candidate.with_extension("exe")),
        ];
        #[cfg(unix)]
        let candidates = [Some(candidate)];
        for candidate in candidates.into_iter().flatten().filter(|p| p.is_file()) {
            let checked: Result<PathBuf> = (|| {
                let resolved = candidate.canonicalize()?;
                check(&resolved)?;
                Ok(resolved)
            })();
            match checked {
                Ok(resolved) => return Ok(resolved),
                Err(error) if error.is::<Cancelled>() => return Err(error),
                Err(error) => {
                    last_error = Some(format!(
                        "{name} at '{}' is not executable: {error}",
                        candidate.display()
                    ))
                }
            }
        }
    }
    Err(last_error
        .unwrap_or_else(|| format!("{name} executable '{}' was not found", path.display()))
        .into())
}

// Both decoders print fixed-width records. Check before trimming fields so
// tabs and other controls cannot disappear into column padding.
pub(crate) fn check_decoder_record(line: &str) -> Result<()> {
    if !line.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
        return Err("The decoder returned a record with invalid characters.".into());
    }
    Ok(())
}

/// Parse the observed jt9 FT8 console format without reading decoder scratch files.
pub fn parse_jt9(
    stdout: &str,
    slot_utc: OffsetDateTime,
    slice: &str,
    dial_hz: i64,
) -> Result<Vec<Decode>> {
    parse_jt9_mode(stdout, slot_utc, slice, dial_hz, Mode::Ft8)
}

pub fn parse_jt9_mode(
    stdout: &str,
    slot_utc: OffsetDateTime,
    slice: &str,
    dial_hz: i64,
    mode: Mode,
) -> Result<Vec<Decode>> {
    let (mut records, bits) = parse_rows(stdout, slot_utc, slice, dial_hz, mode)?;
    crate::callsigns::Callsigns::default().process(&mut records, bits, &[], &Cancel::default());
    Ok(records)
}

fn parse_rows(
    stdout: &str,
    slot_utc: OffsetDateTime,
    slice: &str,
    dial_hz: i64,
    mode: Mode,
) -> Result<(Vec<Decode>, Vec<Option<u128>>)> {
    let mut payloads = Vec::new();
    if !mode.is_jt9() {
        return Err("not a jt9 mode".into());
    }
    let utc = checked_slot_utc(slot_utc)?;
    let hhmmss = utc.format(time::macros::format_description!("[hour][minute][second]"))?;
    let mut records = Vec::new();
    let mut finished = None;
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("<DecodeFinished>") {
            check_decoder_record(rest)?;
            let fields: Vec<_> = rest.split_whitespace().collect();
            if fields.len() != 3 || finished.is_some() {
                return Err("invalid or duplicate jt9 completion record".into());
            }
            let _: i32 = fields[0].parse()?;
            let count: usize = fields[1].parse()?;
            let _: i32 = fields[2].parse()?;
            finished = Some(count);
            continue;
        }
        if !line.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            continue;
        }
        check_decoder_record(line)?;
        if finished.is_some()
            || line.len() <= 24
            || line[..6] != hhmmss
            || &line[20..24] != mode.jt9_marker()
        {
            return Err(format!("unexpected jt9 {mode} candidate: {line:?}").into());
        }
        let (snr_db, dt_s, df_hz) = parse_decoder_fields(line)?;
        let end = line.len().min(61);
        let low_confidence = line.as_bytes().get(60) == Some(&b'?');
        let message = line[24..if low_confidence { 60 } else { end }]
            .trim_end()
            .to_owned();
        if message.is_empty() {
            return Err("invalid jt9 message".into());
        }
        let (line, bits) = if line.len() == 142 && line.as_bytes()[64] == b' ' {
            let payload = &line[65..];
            if !payload.bytes().all(|b| matches!(b, b'0' | b'1')) {
                return Err("invalid jt9 payload".into());
            }
            (&line[..64], Some(u128::from_str_radix(payload, 2)?))
        } else {
            (line, None)
        };
        payloads.push(bits);
        // The optional fixed-width AP annotation is outside the message.
        if line.len() > 64 || (line.len() > 61 && line.as_bytes()[61] != b' ') {
            return Err(format!("unexpected jt9 annotation: {line:?}").into());
        }
        records.push(Decode {
            lower_sideband: false,
            slot_utc: utc,
            snr_db,
            dt_s,
            df_hz,
            mode,
            message,
            slice: slice.into(),
            dial_hz,
            low_confidence,
            off_air: None,
            provenance: Provenance::Replay,
            js8: None,
        });
    }
    if finished != Some(records.len()) {
        return Err(format!(
            "jt9 completion count {finished:?} does not match {} parsed records",
            records.len()
        )
        .into());
    }
    Ok((records, payloads))
}

// Both decoders use Fortran I4,F5.1,I5. Only leading spaces are padding.
// F5.1 can omit the zero before the decimal point.
pub(crate) fn parse_decoder_fields(line: &str) -> Result<(i32, f64, u32)> {
    let field = |range: std::ops::Range<usize>| line.get(range).map(|s| s.trim_start_matches(' '));
    let snr_db = field(6..10)
        .and_then(|s| s.parse().ok())
        .ok_or("invalid decoder SNR field")?;
    const INVALID_DT: &str = "invalid decoder DT field";
    let dt = field(10..15).ok_or(INVALID_DT)?;
    let unsigned = dt.strip_prefix(['+', '-']).unwrap_or(dt);
    let dt_s = match unsigned.as_bytes() {
        [whole @ .., b'.', b'0'..=b'9'] if whole.iter().all(u8::is_ascii_digit) => dt.parse()?,
        _ => return Err(INVALID_DT.into()),
    };
    let df_hz = field(15..20)
        .and_then(|s| s.parse().ok())
        .ok_or("invalid decoder DF field")?;
    Ok((snr_db, dt_s, df_hz))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slot::FRAMES_PER_SLOT;
    use time::macros::datetime;

    const UTC: OffsetDateTime = datetime!(2026-12-04 12:00 UTC);
    const OUTSIDE_UTC_RANGE: [&str; 4] = [
        "0000-01-01T00:00:00+01:00",
        "0000-01-01T00:59:59.999999999+01:00",
        "9999-12-31T16:00:00-08:00",
        "9999-12-31T23:59:45-08:00",
    ];

    #[test]
    fn jt9_utc_range_is_checked_before_parsing_or_running_the_decoder() {
        let mut backend = Jt9Backend {
            callsigns: Default::default(),
            executable: PathBuf::new(),
            workdir: tempfile::tempdir().unwrap(),
            slice: "rx".into(),
            dial_hz: 14_074_000,
            timeout: Duration::from_secs(1),
            mode: Mode::Ft8,
            depth: Depth::Normal,
        };
        for input in OUTSIDE_UTC_RANGE {
            let utc = OffsetDateTime::parse(input, &Rfc3339).unwrap();
            let error = parse_jt9_mode("<DecodeFinished> 0 0 0", utc, "rx", 14_074_000, Mode::Ft8)
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "Decoder slots require a UTC year from 0000 through 9999."
            );
            let slot = Slot {
                utc,
                ..silent_slot()
            };
            let backend_error = backend.decode_slot(slot, &Cancel::new()).unwrap_err();
            assert_eq!(backend_error.to_string(), error.to_string());
        }
    }

    #[test]
    fn jt9_utc_range_includes_both_endpoints_and_midnight_crossings() {
        for (input, clock, expected) in [
            (
                "0000-01-01T01:00:00+01:00",
                "000000",
                "0000-01-01T00:00:00Z",
            ),
            (
                "9999-12-31T15:59:59.999999999-08:00",
                "235959",
                "9999-12-31T23:59:59.999999999Z",
            ),
            (
                "2026-12-05T00:00:00+01:00",
                "230000",
                "2026-12-04T23:00:00Z",
            ),
            (
                "2026-12-31T23:00:00-01:00",
                "000000",
                "2027-01-01T00:00:00Z",
            ),
        ] {
            let input = OffsetDateTime::parse(input, &Rfc3339).unwrap();
            let stdout = format!("{clock} -12 -0.2 2200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0");
            let mut record = parse_jt9(&stdout, input, "rx", 14_074_000)
                .unwrap()
                .remove(0);
            let expected = format!("{expected} -12 -0.2 2200 FT8 CQ K1ABC FN42");
            assert_eq!(record.slot_utc.offset(), UtcOffset::UTC);
            assert_eq!(record.to_string(), expected);
            record.slot_utc = input;
            assert_eq!(record.to_string(), expected);
        }
    }

    #[test]
    fn decode_display_preserves_the_original_offset_outside_the_utc_range() {
        let stdout = "120000 -12 -0.2 2200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0";
        let mut record = parse_jt9(stdout, UTC, "rx", 14_074_000).unwrap().remove(0);
        for input in OUTSIDE_UTC_RANGE {
            record.slot_utc = OffsetDateTime::parse(input, &Rfc3339).unwrap();
            assert_eq!(
                record.to_string(),
                format!("{input} -12 -0.2 2200 FT8 CQ K1ABC FN42")
            );
        }
        let earliest = time::Date::MIN
            .midnight()
            .assume_offset(time::macros::offset!(+01:00));
        record.slot_utc = earliest;
        record.lower_sideband = true;
        assert_eq!(
            record.to_string(),
            format!("{earliest} -12 -0.2 -2200 FT8 CQ K1ABC FN42")
        );
    }

    #[test]
    fn parse_candidates_and_annotations() {
        let message = "K1ABC <W9XYZ> RR73; CQ TEST";
        let stdout = format!(
            "120000 -12 -0.2 2200 ~  {message:<36}? a1\r\n120000  23  0.0 1200 ~  CQ K1ABC FN42\r\n<DecodeFinished>   0   2        0\r\n"
        );
        let records = parse_jt9(&stdout, UTC, "ft8", 14_074_000).unwrap();
        let decode = &records[0];
        assert_eq!(decode.message, message);
        assert_eq!(decode.snr_db, -12);
        assert_eq!(decode.dt_s, -0.2);
        assert_eq!(decode.df_hz, 2200);
        assert!(decode.low_confidence);
        assert_eq!(decode.dial_hz, 14_074_000);
        assert_eq!(
            decode.to_string(),
            "2026-12-04T12:00:00Z -12 -0.2 2200 FT8 K1ABC <W9XYZ> RR73; CQ TEST"
        );
        assert!(!records[1].low_confidence);
    }

    #[test]
    fn jt9_wav_offsets_are_checked_after_the_completion_count() {
        for (mode, marker) in [(Mode::Ft8, '~'), (Mode::Ft4, '+')] {
            let output = |df_hz: u32, count: usize| {
                format!(
                    "120000  23  0.0 1200 {marker}  CQ K1ABC FN42\n\
                     120000  24 -0.2{df_hz:5} {marker}  K2ABC W1XYZ -09\n\
                     <DecodeFinished> 0 {count} 0"
                )
            };
            let wav = |stdout: &str| parse_jt9_wav(stdout, UTC, "slice", 0, mode);
            let (records, _) = wav(&output(5999, 2)).unwrap();
            assert_eq!(records.len(), 2);
            assert_eq!(records[1].df_hz, 5999);
            for hz in [6000, 12345] {
                let stdout = output(hz, 2);
                let parsed = parse_jt9_mode(&stdout, UTC, "slice", 0, mode).unwrap();
                assert_eq!(parsed[1].df_hz, hz);
                let error = wav(&stdout).unwrap_err().to_string();
                assert!(error.contains(&format!("{hz} Hz")), "{error}");
                assert!(error.contains("below 6000 Hz"), "{error}");
            }
            let error = wav(&output(12345, 1)).unwrap_err().to_string();
            assert!(error.contains("jt9 completion count"), "{error}");
        }
    }

    #[test]
    fn ft4_candidate_retains_fractional_utc_and_requires_its_marker() {
        let utc = datetime!(2026-12-04 12:00:07.5 UTC);
        let stdout = "120007  24 -0.2 1500 +  K2ABC W1XYZ -09\n<DecodeFinished> 0 1 0";
        let records = parse_jt9_mode(stdout, utc, "ft4", 14_080_000, Mode::Ft4).unwrap();
        assert_eq!(records[0].slot_utc, utc);
        assert_eq!(records[0].mode, Mode::Ft4);
        assert_eq!(records[0].message, "K2ABC W1XYZ -09");
        assert!(parse_jt9_mode(stdout, utc, "ft8", 14_074_000, Mode::Ft8).is_err());
        assert!(
            parse_jt9_mode(
                &stdout.replace(" +  ", " ~  "),
                utc,
                "ft4",
                14_080_000,
                Mode::Ft4
            )
            .is_err()
        );
    }

    #[test]
    fn control_bytes_cannot_hide_in_fixed_width_records() {
        for (mode, marker) in [(Mode::Ft8, '~'), (Mode::Ft4, '+')] {
            let row = format!("120000 -12 -0.2 2200 {marker}  {:<37} a1", "CQ K1ABC FN42");
            let output = format!("{row}\r\n<DecodeFinished>   0   1        0\r\n");
            let parse = |s: &str| parse_jt9_mode(s, UTC, "rx", 14_074_000, mode);
            let records = parse(&format!("diagnostic\t…\n{output}")).unwrap();
            assert_eq!(records[0].message, "CQ K1ABC FN42");
            let mut bytes = output.into_bytes();
            for pos in 0..bytes.len() {
                let original = bytes[pos];
                if matches!(original, b'\r' | b'\n') {
                    continue;
                }
                for byte in (0..=31).chain([127]).filter(|&b| b != b'\n') {
                    bytes[pos] = byte;
                    assert!(
                        parse(std::str::from_utf8(&bytes).unwrap()).is_err(),
                        "{mode} accepted byte {byte} at offset {pos}"
                    );
                }
                bytes[pos] = original;
            }
        }
    }

    #[test]
    fn no_decodes_is_distinct_from_bad_output() {
        assert!(
            parse_jt9("<DecodeFinished>   0   0        0", UTC, "ft8", 0)
                .unwrap()
                .is_empty()
        );
        for bad in [
            "",
            "<DecodeFinished>   0   1        0",
            "120000  23  0.0 1200 ~  CQ K1ABC FN42",
            "120000  23  NaN 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0",
            "120015  23  0.0 1200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0",
            "120000 malformed\n<DecodeFinished> 0 0 0",
            "<DecodeFinished> 0 0 0\n<DecodeFinished> 0 0 0",
        ] {
            assert!(parse_jt9(bad, UTC, "ft8", 0).is_err(), "{bad}");
        }
    }

    #[test]
    fn jt9_integer_fields_must_end_with_a_digit() {
        let read = |snr: &str, df: &str| {
            let output = format!("120000{snr} -0.2{df} ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0");
            parse_jt9(&output, UTC, "ft8", 14_074_000)
                .map(|records| (records[0].snr_db, records[0].df_hz))
        };
        assert_eq!(read(" +12", " +123").unwrap(), (12, 123));
        assert_eq!(read("-123", "12345").unwrap(), (-123, 12345));
        // A lost final digit must not turn -12 dB into -1 dB or 1500 Hz into 150 Hz.
        for (snr, df) in [
            (" -1 ", " 1500"),
            (" -12", " 150 "),
            ("\t-12", " 1500"),
            (" -12", "\t1500"),
        ] {
            assert!(read(snr, df).is_err(), "{snr:?} {df:?}");
        }
    }

    #[test]
    fn jt9_dt_field_requires_fixed_tenths() {
        let read = |dt: &str| {
            let output = format!("120000 -12{dt} 2200 ~  CQ K1ABC FN42\n<DecodeFinished> 0 1 0");
            parse_jt9(&output, UTC, "ft8", 14_074_000).map(|records| records[0].dt_s)
        };
        for (field, expected) in [
            ("   .1", 0.1_f64),
            ("  -.1", -0.1),
            (" +0.2", 0.2),
            (" -0.0", -0.0),
            ("-99.9", -99.9),
            ("999.9", 999.9),
        ] {
            assert_eq!(
                read(field).unwrap().to_bits(),
                expected.to_bits(),
                "{field:?}"
            );
        }
        for field in [
            "1e100", "99999", " 1e-1", " 0.10", " 0.1 ", "  0. ", "\t 0.1", "1 2.3", "--1.2",
            "*****",
        ] {
            assert!(read(field).is_err(), "{field:?}");
        }
    }

    #[test]
    fn lookup_errors_identify_jt9() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("custom decoder.exe");
        let check = |expected: String| {
            for error in [
                Jt9Backend::new(&path, "ft8".into(), 0)
                    .map(drop)
                    .unwrap_err(),
                probe_executable(&path).unwrap_err(),
            ] {
                assert!(error.to_string().starts_with(&expected), "{error}");
            }
        };
        check(format!("jt9 executable '{}' was not found", path.display()));
        fs::write(&path, b"not executable").unwrap();
        check(format!("jt9 at '{}' is not executable: ", path.display()));
    }

    #[test]
    fn bounded_read_drains_even_after_limit() {
        let input = vec![b'x'; 12_345];
        let mut remaining = &input[..];
        let output = read_bounded(&mut remaining, 32).unwrap();
        assert_eq!(output.bytes.len(), 32);
        assert!(output.truncated);
        assert!(remaining.is_empty());
    }

    #[cfg(unix)]
    fn isolated_pipe_test(name: &str, case: impl FnOnce()) {
        // Another test can fork between pipe creation and close. Until exec, its
        // child holds the same descriptors even with close-on-exec set.
        const KEY: &str = "TDIGI_TEST_PIPE_LIFETIME";
        if env::var(KEY).as_deref() == Ok(name) {
            case();
            return;
        }
        // Use the decoder's spawn lock on macOS so the harness cannot
        // inherit another test's pipe before FD_CLOEXEC is set.
        let (child, _) = ProcessTree::spawn(
            Command::new(env::current_exe().unwrap())
                .args(["--exact", name, "--nocapture"])
                .env(KEY, name)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )
        .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(
            String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{result:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn retained_writers_lose_both_readers_on_exit_cancel_and_timeout() {
        isolated_pipe_test(
            "decoder::tests::retained_writers_lose_both_readers_on_exit_cancel_and_timeout",
            check_retained_writers,
        );
    }

    #[cfg(unix)]
    fn check_retained_writers() {
        use std::{io::Write, os::fd::OwnedFd, sync::mpsc};

        let long = Duration::from_secs(10);
        for (script, timeout, flood, expected) in [
            ("exit 0", long, false, "decoder output pipes did not close"),
            (
                "while :; do printf '%4096s' ''; printf '%4096s' '' >&2; done",
                long,
                true,
                "decoder cancelled",
            ),
            ("exec sleep 5", Duration::ZERO, false, "decoder timed out"),
        ] {
            // Keep copies of the wrapper's writers outside its process group.
            let (out, stdout) = std::io::pipe().unwrap();
            let (err, stderr) = std::io::pipe().unwrap();
            let (mut child, tree) = ProcessTree::spawn(
                Command::new("/bin/sh")
                    .args(["-c", script])
                    .stdout(stdout.try_clone().unwrap())
                    .stderr(stderr.try_clone().unwrap()),
            )
            .unwrap();
            child.stdout = Some(OwnedFd::from(out).into());
            child.stderr = Some(OwnedFd::from(err).into());
            let signal = Cancel::new();
            let writer = flood.then(|| {
                let signal = signal.clone();
                let mut out = stdout.try_clone().unwrap();
                let mut err = stderr.try_clone().unwrap();
                thread::spawn(move || {
                    // Verify that both streams are draining before cancelling
                    // the continuously writing helper.
                    for _ in 0..64 {
                        out.write_all(&[1; 4096]).unwrap();
                        err.write_all(&[2; 4096]).unwrap();
                    }
                    signal.cancel();
                })
            });
            let (tx, rx) = mpsc::channel();
            let worker = thread::spawn(move || {
                let _ = tx.send(collect_decoder(child, tree, timeout, &signal));
            });
            let result = rx.recv_timeout(Duration::from_secs(3)).unwrap();
            worker.join().unwrap();
            if let Some(writer) = writer {
                writer.join().unwrap();
            }
            let error = result.unwrap_err().to_string();
            assert!(error.starts_with(expected), "{error}");
            let writes =
                [stdout, stderr].map(|mut writer| writer.write(b"x").map_err(|e| e.kind()));
            assert_eq!(writes, [Err(std::io::ErrorKind::BrokenPipe); 2], "{error}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn expired_grace_only_drains_buffered_output_from_closed_writers() {
        isolated_pipe_test(
            "decoder::tests::expired_grace_only_drains_buffered_output_from_closed_writers",
            check_expired_grace,
        );
    }

    #[cfg(unix)]
    fn check_expired_grace() {
        use std::os::fd::OwnedFd;

        let (out, writer) = std::io::pipe().unwrap();
        let (mut child, _) = ProcessTree::spawn(
            Command::new("/bin/sh")
                .args(["-c", "printf tail; printf warning >&2"])
                .stdout(writer.try_clone().unwrap())
                .stderr(Stdio::piped()),
        )
        .unwrap();
        child.stdout = Some(OwnedFd::from(out).into());
        assert!(child.wait().unwrap().success());
        let mut pipes = DecoderPipes::default();
        // Readable bytes alone must not let an open writer extend the deadline.
        let error = pipes.poll(&mut child, true).unwrap_err();
        assert_eq!(error.to_string(), PIPE_DRAIN_ERROR);
        drop(writer);
        pipes.poll(&mut child, true).unwrap();
        assert_eq!(pipes.stdout.bytes, b"tail");
        assert_eq!(pipes.stderr.bytes, b"warning");
    }

    #[cfg(unix)]
    #[test]
    fn decoder_drains_both_streams_and_keeps_the_last_bytes() {
        let run = |script: &str| {
            let shell = Path::new("/bin/sh");
            let mut command = Command::new(shell);
            command.args(["-c", script]);
            run_decoder(command, shell, Duration::from_secs(30), &Cancel::new())
        };
        let prefix = STDOUT_LIMIT - 3;
        let output = run(&format!(
            "printf '%{STDOUT_LIMIT}s' '' >&2; printf '%{prefix}sEND' ''"
        ))
        .unwrap();
        assert_eq!(output.len(), STDOUT_LIMIT);
        assert!(output.ends_with("END"));

        let overflow = format!("printf '%{}s' ''", STDOUT_LIMIT + 1);
        let error = run(&overflow).unwrap_err();
        assert_eq!(error.to_string(), "decoder stdout exceeded its limit");

        let error = run(&format!(
            "{overflow}; printf '%{}s' '' >&2; exit 23",
            STDERR_LIMIT + 1
        ))
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "decoder exited with exit status: 23: {} [truncated]",
                " ".repeat(STDERR_LIMIT)
            )
        );
    }

    #[cfg(unix)]
    fn fake_decoder(dir: &Path, script: &str) -> Jt9Backend {
        let exe = dir.join("fake decoder with spaces");
        crate::test_script::write(&exe, format!("#!/bin/sh\n{script}\n"));
        Jt9Backend::new(&exe, "ft8".into(), 0).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn cancelled_launch_probe_reaps_the_child() {
        let dir = tempfile::tempdir().unwrap();
        let decoder = fake_decoder(
            dir.path(),
            r#"echo $$ > "$0.pid"
            : > "$0.ready"
            exec sleep 30"#,
        );
        let path = &decoder.executable;
        let ready = path.with_extension("ready");
        let cancel = Cancel::new();
        thread::scope(|scope| {
            let worker = scope.spawn(|| probe_executable_cancellable(path, &cancel));
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ready.is_file() && !worker.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            cancel.cancel();
            let error = worker.join().unwrap().unwrap_err();
            assert!(ready.is_file(), "probe did not start: {error}");
            assert!(error.is::<Cancelled>(), "{error}");
        });
        let pid = fs::read_to_string(path.with_extension("pid"))
            .unwrap()
            .trim()
            .parse::<libc::pid_t>()
            .unwrap();
        // SAFETY: Only query the probe's PID, without blocking or requesting status.
        let result = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
        assert_eq!(result, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }

    fn silent_slot() -> Slot {
        Slot {
            utc: UTC,
            pcm: vec![0; FRAMES_PER_SLOT],
            clipped: 0,
        }
    }

    #[cfg(unix)]
    #[test]
    fn configured_depth_reaches_jt9_for_both_digital_modes() {
        let dir = tempfile::tempdir().unwrap();
        for mode in [Mode::Ft8, Mode::Ft4] {
            for (depth, expected) in [(Depth::Fast, "1"), (Depth::Normal, "2"), (Depth::Deep, "3")]
            {
                let exe = dir.path().join(format!("decoder-{mode}-{expected}"));
                crate::test_script::write(
                    &exe,
                    format!(
                        "#!/bin/sh\ntest \"$6\" = -d && test \"$7\" = {expected} || exit 12\necho '<DecodeFinished> 0 0 0'\n"
                    ),
                );
                let mut backend =
                    Jt9Backend::with_depth(&exe, "slice".into(), 14_074_000, mode, depth).unwrap();
                let slot = Slot {
                    utc: UTC,
                    pcm: vec![0; mode.frames_per_slot()],
                    clipped: 0,
                };
                assert!(
                    backend
                        .decode_slot(slot, &Cancel::new())
                        .unwrap()
                        .is_empty()
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn private_writable_workdir_and_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let mut decoder = fake_decoder(
            dir.path(),
            r#"test -f "${14}" || exit 3
            touch scratch.tmp || exit 4
            echo '<DecodeFinished> 0 0 0'"#,
        );
        let workdir = decoder.workdir.path().to_owned();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&workdir).unwrap().permissions().mode() & 0o077,
            0
        );
        assert!(
            decoder
                .decode_slot(silent_slot(), &Cancel::new())
                .unwrap()
                .is_empty()
        );
        assert!(workdir.join("scratch.tmp").is_file());
        assert!(!workdir.join("261204_120000.wav").exists());
        drop(decoder);
        assert!(!workdir.exists());
    }

    #[test]
    fn wrapper_descendant_does_not_block_cancel() {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let mut decoder = fake_decoder(dir.path(), "(echo ready > ready; exec sleep 30) & wait");
        #[cfg(windows)]
        let mut decoder = {
            let exe = dir.path().join("wrapper.cmd");
            fs::write(
                &exe,
                concat!(
                    "@echo off\r\n",
                    "cmd.exe /D /C \"echo ready>ready & ping.exe -n 31 127.0.0.1 >nul\"\r\n",
                ),
            )
            .unwrap();
            Jt9Backend::new(&exe, "ft8".into(), 0).unwrap()
        };
        let ready = decoder.workdir.path().join("ready");
        let cancel = Cancel::new();
        let signal = cancel.clone();
        let trigger = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let observed = loop {
                if ready.is_file() {
                    break true;
                }
                if Instant::now() >= deadline {
                    break false;
                }
                thread::sleep(Duration::from_millis(5));
            };
            let cancelled_at = Instant::now();
            signal.cancel();
            (observed, cancelled_at)
        });
        let result = decoder.decode_slot(silent_slot(), &cancel);
        let (observed, cancelled_at) = trigger.join().unwrap();
        assert!(observed, "descendant did not become ready: {result:?}");
        assert!(result.unwrap_err().to_string().contains("cancelled"));
        assert!(cancelled_at.elapsed() < Duration::from_secs(1));
        assert!(!decoder.workdir.path().join("261204_120000.wav").exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn concurrent_decoders_do_not_keep_each_others_pipes_open() {
        use std::{os::fd::AsRawFd, sync::Barrier};

        let timeout_ms = PIPE_DRAIN_GRACE.as_millis() as libc::c_int;
        for _ in 0..32 {
            let start = Barrier::new(8);
            let children = thread::scope(|scope| {
                let workers: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            let mut cmd = Command::new("/bin/cat");
                            cmd.stdin(Stdio::piped())
                                .stdout(Stdio::piped())
                                .stderr(Stdio::piped());
                            start.wait();
                            ProcessTree::spawn(&mut cmd).unwrap()
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|w| w.join().unwrap())
                    .collect::<Vec<_>>()
            });
            // Keep the other cats alive on stdin while checking each empty pipe for EOF.
            let mut held = 0;
            for (mut child, tree) in children {
                tree.terminate().unwrap();
                child.wait().unwrap();
                for fd in [
                    child.stdout.as_ref().unwrap().as_raw_fd(),
                    child.stderr.as_ref().unwrap().as_raw_fd(),
                ] {
                    let mut poll = libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    // SAFETY: poll gets one live descriptor and a writable pollfd.
                    let ready = unsafe { libc::poll(&mut poll, 1, timeout_ms) };
                    assert!(
                        ready >= 0,
                        "poll failed: {}",
                        std::io::Error::last_os_error()
                    );
                    if poll.revents & libc::POLLHUP == 0 {
                        held += 1;
                    }
                }
            }
            assert_eq!(held, 0, "a sibling still holds a decoder pipe open");
        }
    }

    #[cfg(unix)]
    #[test]
    fn wrapper_exit_closes_inherited_pipes() {
        let dir = tempfile::tempdir().unwrap();
        let mut decoder = fake_decoder(dir.path(), "sleep 30 & echo '<DecodeFinished> 0 0 0'");
        let start = Instant::now();
        assert!(
            decoder
                .decode_slot(silent_slot(), &Cancel::new())
                .unwrap()
                .is_empty()
        );
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[cfg(unix)]
    #[test]
    fn timeout_reaps_and_removes_wav() {
        let dir = tempfile::tempdir().unwrap();
        let mut decoder = fake_decoder(dir.path(), "exec sleep 10");
        decoder.timeout = Duration::from_millis(50);
        let result = decoder.decode_slot(silent_slot(), &Cancel::new());
        assert!(result.unwrap_err().to_string().contains("timed out"));
        assert!(!decoder.workdir.path().join("261204_120000.wav").exists());
    }
}
