use super::{
    GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo, block_samples, make_block, take_first,
    validate_rate,
};
use crate::{
    Cancel, Cancelled, Result,
    config::{SoapyGain, local_soapy_driver},
    radio::{CentreProvenance, RetuneOutcome, TuningCapability, TuningRange},
};
use num_complex::{Complex, Complex32};
use serde::Serialize;
use soapysdr::{Args, Device, Direction::Rx, ErrorCode, Format, RxStream};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use time::OffsetDateTime;

const READ_TIMEOUT_US: i64 = 100_000;
const IDLE_TIMEOUT: Duration = Duration::from_secs(5);

fn check_cancel(cancel: &Cancel) -> Result<()> {
    if cancel.is_cancelled() {
        Err(Cancelled.into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverModel {
    BlogV4,
    BlogV4Lite,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceiverProfile {
    pub model: ReceiverModel,
    pub direct_sampling: bool,
    pub bias_tee: bool,
    pub hf_upconverter: bool,
}

fn receiver_profile(driver: &str, manufacturer: &str, product: &str) -> ReceiverProfile {
    let model = match (driver, manufacturer, product) {
        ("rtlsdr", "RTLSDRBlog", "Blog V4") => ReceiverModel::BlogV4,
        ("rtlsdr", "RTLSDRBlog", "Blog V4L") => ReceiverModel::BlogV4Lite,
        _ => ReceiverModel::Other,
    };
    ReceiverProfile {
        model,
        direct_sampling: false,
        bias_tee: false,
        hf_upconverter: matches!(model, ReceiverModel::BlogV4 | ReceiverModel::BlogV4Lite),
    }
}

#[derive(Clone, Debug)]
pub struct DeviceDescriptor {
    pub driver: String,
    pub serial: String,
    pub label: String,
    // Some modules need address or index keys beyond the serial to reopen a device.
    args: HashMap<String, String>,
}

impl DeviceDescriptor {
    pub fn profile(&self) -> ReceiverProfile {
        receiver_profile(
            &self.driver,
            self.args.get("manufacturer").map_or("", String::as_str),
            self.args.get("product").map_or("", String::as_str),
        )
    }

    pub fn receiver_label(&self) -> String {
        if self.driver != "rtlsdr" {
            return self.label.clone();
        }
        let profile = self.profile();
        let model = match profile.model {
            ReceiverModel::BlogV4 => "RTL-SDR Blog V4",
            ReceiverModel::BlogV4Lite => "RTL-SDR Blog V4 Lite",
            ReceiverModel::Other => &self.label,
        };
        let mode = if profile.direct_sampling {
            "direct sampling"
        } else {
            "tuner mode"
        };
        let power = if profile.bias_tee { "on" } else { "off" };
        format!("{model} — {mode}, bias tee {power}")
    }

    fn include_blog_hf(&self, frequencies: &mut Vec<NumericRange>) {
        // SoapyRTLSDR 0.3.4 recognizes V4, but advertises a 24 MHz floor for V4L.
        if self.profile().hf_upconverter && !frequencies.iter().any(|r| r.contains(300_000.0)) {
            frequencies.push(NumericRange {
                minimum: 300_000.0,
                maximum: 24_000_000.0,
                step: 0.0,
            });
        }
    }

    fn device(&self, cancel: &Cancel) -> Result<Device> {
        check_cancel(cancel)?;
        // SoapyRTLSDR opens by serial even when enumeration supplied a USB index.
        // Recheck at both probe and stream open in case the attached devices changed.
        if self.driver == "rtlsdr" {
            let current = resolve(&self.driver, &self.serial, cancel)?;
            if current.serial != self.serial || current.profile() != self.profile() {
                return Err("selected RTL-SDR is no longer available; scan again".into());
            }
        }
        let args: Args = self
            .args
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let device = Device::new(args)?;
        check_cancel(cancel)?;
        Ok(device)
    }
}

fn scan(mut args: Args, cancel: &Cancel) -> Result<Vec<DeviceDescriptor>> {
    check_cancel(cancel)?;
    args.set("soapy_remote_no_deeper", "");
    let devices = soapysdr::enumerate(args)?;
    check_cancel(cancel)?;
    Ok(devices
        .into_iter()
        .filter_map(|args| {
            let driver = args.get("driver")?;
            if !local_soapy_driver(driver) {
                return None;
            }
            Some(DeviceDescriptor {
                driver: driver.to_owned(),
                serial: args.get("serial").unwrap_or_default().to_owned(),
                label: args.get("label").unwrap_or(driver).to_owned(),
                args: (&args).into(),
            })
        })
        .collect())
}

pub fn enumerate(cancel: &Cancel) -> Result<Vec<DeviceDescriptor>> {
    scan(Args::new(), cancel)
}

fn scan_driver(driver: &str, serial: &str, cancel: &Cancel) -> Result<Vec<DeviceDescriptor>> {
    if !local_soapy_driver(driver) || serial.contains('\0') {
        return Err("unsupported Soapy driver or invalid serial".into());
    }
    let mut args = Args::new();
    args.set("driver", driver);
    if driver != "rtlsdr" && !serial.is_empty() {
        args.set("serial", serial);
    }
    Ok(scan(args, cancel)?
        .into_iter()
        .filter(|device| device.driver == driver && (serial.is_empty() || device.serial == serial))
        .collect())
}

pub fn enumerate_driver(driver: &str, cancel: &Cancel) -> Result<Vec<DeviceDescriptor>> {
    scan_driver(driver, "", cancel)
}

pub fn resolve(driver: &str, serial: &str, cancel: &Cancel) -> Result<DeviceDescriptor> {
    let mut matches = scan_driver(driver, serial, cancel)?.into_iter();
    let device = matches.next().ok_or_else(|| {
        format!("no Soapy RX device matches driver {driver:?}, serial {serial:?}")
    })?;
    if let Some(second) = matches.next() {
        if driver == "rtlsdr" && second.serial == device.serial {
            return Err(format!(
                "Ambiguous RTL-SDR serial {:?}. Dongles need distinct serials; set each one separately with rtl_eeprom -s.",
                device.serial
            ).into());
        }
        return Err(
            format!("ambiguous Soapy selector for driver {driver:?}, serial {serial:?}").into(),
        );
    }
    Ok(device)
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct NumericRange {
    pub minimum: f64,
    pub maximum: f64,
    pub step: f64,
}

impl From<soapysdr::Range> for NumericRange {
    fn from(range: soapysdr::Range) -> Self {
        Self {
            minimum: range.minimum,
            maximum: range.maximum,
            step: range.step,
        }
    }
}

impl NumericRange {
    pub fn contains(&self, value: f64) -> bool {
        if !(self.minimum..=self.maximum).contains(&value) {
            return false;
        }
        if self.step == 0.0 {
            return true;
        }
        let steps = (value - self.minimum) / self.step;
        self.step > 0.0 && (steps - steps.round()).abs() <= 1e-7
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub channels: usize,
    pub formats: Vec<String>,
    pub rates: Vec<NumericRange>,
    pub frequencies: Vec<NumericRange>,
    pub auto_gain: bool,
    pub manual_gain: Option<NumericRange>,
}

impl Capabilities {
    pub fn validate(&self, rate: u32, freq_hz: i64, gain: SoapyGain) -> Result<()> {
        validate_rate(rate)?;
        if !self
            .rates
            .iter()
            .any(|range| range.contains(f64::from(rate)))
        {
            return Err(format!("Soapy device does not advertise requested rate {rate} Hz").into());
        }
        if freq_hz <= 0
            || !self
                .frequencies
                .iter()
                .any(|range| range.contains(freq_hz as f64))
        {
            return Err(format!(
                "Soapy device does not advertise requested frequency {freq_hz} Hz"
            )
            .into());
        }
        match gain {
            SoapyGain::Auto if !self.auto_gain => {
                Err("Soapy device does not support automatic gain".into())
            }
            SoapyGain::ManualDb(db)
                if !db.is_finite() || !self.manual_gain.is_some_and(|range| range.contains(db)) =>
            {
                Err(format!(
                    "manual gain {db} dB is outside the Soapy device's supported gain range"
                )
                .into())
            }
            _ => Ok(()),
        }
    }
}

fn capabilities(
    device: &Device,
    selector: &DeviceDescriptor,
    channel: usize,
) -> Result<Capabilities> {
    let channels = device.num_channels(Rx)?;
    if channel >= channels {
        return Err(format!("RX channel {channel} unavailable ({channels} RX channels)").into());
    }
    let formats = device.stream_formats(Rx, channel)?;
    if !formats.contains(&Format::CF32) && !formats.contains(&Format::CS16) {
        return Err("RX channel does not advertise CF32 or CS16".into());
    }
    if !formats.contains(&Format::CF32) {
        cs16_scale(device, selector, channel)?;
    }
    let mut frequencies: Vec<NumericRange> = device
        .frequency_range(Rx, channel)?
        .into_iter()
        .map(Into::into)
        .collect();
    selector.include_blog_hf(&mut frequencies);
    let range = device.gain_range(Rx, channel)?;
    // Some drivers expose only an overall gain control, without named stages.
    let manual_gain = (range.maximum > range.minimum
        || !device.list_gains(Rx, channel)?.is_empty())
    .then(|| range.into());
    Ok(Capabilities {
        channels,
        formats: formats.into_iter().map(|f| f.as_str().to_owned()).collect(),
        rates: device
            .get_sample_rate_range(Rx, channel)?
            .into_iter()
            .map(Into::into)
            .collect(),
        frequencies,
        auto_gain: device.has_gain_mode(Rx, channel)?,
        manual_gain,
    })
}

pub fn probe(selector: &DeviceDescriptor, channel: usize, cancel: &Cancel) -> Result<Capabilities> {
    let device = selector.device(cancel)?;
    let caps = capabilities(&device, selector, channel)?;
    check_cancel(cancel)?;
    Ok(caps)
}

fn cs16_scale(device: &Device, selector: &DeviceDescriptor, channel: usize) -> Result<f32> {
    let (format, scale) = device.native_stream_format(Rx, channel)?;
    // SoapyRTLSDR converts normalized CS8 to CS16 by multiplying by SHRT_MAX.
    if selector.driver == "rtlsdr" && format == Format::CS8 {
        return Ok(f32::from(i16::MAX));
    }
    if format != Format::CS16 || !(1.0..=32768.0).contains(&scale) {
        return Err("no documented CS16 full scale for this receiver".into());
    }
    Ok(scale as f32)
}

fn apply_rtl_profile(device: &Device, profile: ReceiverProfile) -> Result<()> {
    let direct_sampling = u8::from(profile.direct_sampling).to_string();
    device.write_setting("direct_samp", &direct_sampling)?;
    if device.read_setting("direct_samp")? != direct_sampling {
        return Err("SoapyRTLSDR failed to select tuner mode (direct_samp=0)".into());
    }
    // SoapyRTLSDR builds without bias-tee support return an empty setting.
    if !device.read_setting("biastee")?.is_empty() {
        let bias_tee = profile.bias_tee.to_string();
        device.write_setting("biastee", &bias_tee)?;
        if device.read_setting("biastee")? != bias_tee {
            return Err("SoapyRTLSDR failed to disable bias-tee power".into());
        }
    }
    Ok(())
}

fn check_readback(name: &str, requested: f64, actual: f64) -> Result<()> {
    if !actual.is_finite() || (actual - requested).abs() > 1e-6 {
        return Err(format!("Soapy {name}: requested {requested} Hz, driver read back {actual} Hz; select a supported value").into());
    }
    Ok(())
}

fn configure_gain(
    device: &Device,
    selector: &DeviceDescriptor,
    channel: usize,
    caps: &Capabilities,
    gain: SoapyGain,
) -> Result<Option<f64>> {
    if caps.auto_gain && !matches!(gain, SoapyGain::DriverDefault) {
        let enable = matches!(gain, SoapyGain::Auto);
        device.set_gain_mode(Rx, channel, enable)?;
        if device.gain_mode(Rx, channel)? != enable {
            return Err("Soapy gain mode readback differs from request".into());
        }
    }
    if let SoapyGain::ManualDb(db) = gain {
        device.set_gain(Rx, channel, db)?;
        let actual = device.gain(Rx, channel)?;
        if !actual.is_finite() {
            return Err("Soapy returned nonfinite manual gain".into());
        }
        return Ok(Some(actual));
    }
    // SoapyRTLSDR reports the cached manual setting while AGC is active.
    if selector.driver == "rtlsdr"
        && (matches!(gain, SoapyGain::Auto) || (caps.auto_gain && device.gain_mode(Rx, channel)?))
    {
        return Ok(None);
    }
    Ok(caps
        .manual_gain
        .and_then(|_| device.gain(Rx, channel).ok())
        .filter(|v| v.is_finite()))
}

enum Samples {
    Float {
        stream: RxStream<Complex32>,
        buffer: Vec<Complex32>,
    },
    Signed {
        stream: RxStream<Complex<i16>>,
        buffer: Vec<Complex<i16>>,
        scale: f32,
    },
}

impl Samples {
    fn activate(
        device: &Device,
        channel: usize,
        selector: &DeviceDescriptor,
        caps: &Capabilities,
        cancel: &Cancel,
    ) -> Result<Self> {
        if !caps.formats.iter().any(|format| format == "CF32") {
            return Self::signed(device, selector, channel, cancel);
        }
        match device.rx_stream::<Complex32>(&[channel]) {
            Ok(mut stream) => {
                let buffer = vec![Complex32::default(); buffer_len(stream.mtu()?)?];
                check_cancel(cancel)?;
                stream.activate(None)?;
                Ok(Self::Float { stream, buffer })
            }
            Err(error) if !caps.formats.iter().any(|f| f == "CS16") => Err(error.into()),
            Err(float_error) => {
                check_cancel(cancel)?;
                Self::signed(device, selector, channel, cancel).map_err(|signed_error| {
                    if cancel.is_cancelled() {
                        Cancelled.into()
                    } else {
                        format!("CF32 setup: {float_error}; CS16 fallback: {signed_error}").into()
                    }
                })
            }
        }
    }

    fn signed(
        device: &Device,
        selector: &DeviceDescriptor,
        channel: usize,
        cancel: &Cancel,
    ) -> Result<Self> {
        let scale = cs16_scale(device, selector, channel)?;
        let mut stream = device.rx_stream::<Complex<i16>>(&[channel])?;
        let buffer = vec![Complex::default(); buffer_len(stream.mtu()?)?];
        check_cancel(cancel)?;
        stream.activate(None)?;
        Ok(Self::Signed {
            stream,
            buffer,
            scale,
        })
    }

    fn deactivate(&mut self) -> Result<()> {
        match self {
            Self::Float { stream, .. } => stream.deactivate(None)?,
            Self::Signed { stream, .. } => stream.deactivate(None)?,
        }
        Ok(())
    }

    fn read(&mut self, max_samples: usize) -> std::result::Result<Vec<Complex32>, soapysdr::Error> {
        match self {
            Self::Float { stream, buffer } => {
                let buffer_len = buffer.len().min(max_samples);
                let requested = &mut buffer[..buffer_len];
                let count = stream.read(&mut [requested], READ_TIMEOUT_US)?;
                let valid = buffer
                    .get(..buffer_len)
                    .and_then(|b| b.get(..count))
                    .ok_or_else(invalid_read_count)?;
                Ok(valid.to_vec())
            }
            Self::Signed {
                stream,
                buffer,
                scale,
            } => {
                let buffer_len = buffer.len().min(max_samples);
                let requested = &mut buffer[..buffer_len];
                let count = stream.read(&mut [requested], READ_TIMEOUT_US)?;
                let valid = buffer
                    .get(..buffer_len)
                    .and_then(|b| b.get(..count))
                    .ok_or_else(invalid_read_count)?;
                Ok(valid
                    .iter()
                    .map(|s| Complex32::new(f32::from(s.re) / *scale, f32::from(s.im) / *scale))
                    .collect())
            }
        }
    }
}

fn invalid_read_count() -> soapysdr::Error {
    soapysdr::Error {
        code: ErrorCode::StreamError,
        message: "driver returned more samples than requested".into(),
    }
}

fn buffer_len(mtu: usize) -> Result<usize> {
    if mtu == 0 {
        return Err("Soapy receiver reported zero MTU".into());
    }
    Ok(mtu.min(super::BLOCK_SAMPLES))
}

pub struct SoapySource {
    info: SourceInfo,
    gain_db: Option<f64>,
    stream: Option<Samples>,
    device: Device,
    channel: usize,
    selector: DeviceDescriptor,
    caps: Capabilities,
    gain: SoapyGain,
    interactive: bool,
    provenance: CentreProvenance,
    settling_remaining: usize,
    next_index: u64,
    first: Option<ReadOutcome>,
    last_progress: Instant,
}

impl SoapySource {
    pub fn open(
        selector: &DeviceDescriptor,
        channel: usize,
        rate: u32,
        freq_hz: i64,
        gain: SoapyGain,
        cancel: &Cancel,
    ) -> Result<Self> {
        let device = selector.device(cancel)?;
        let caps = capabilities(&device, selector, channel)?;
        caps.validate(rate, freq_hz, gain)?;
        check_cancel(cancel)?;
        let profile = selector.profile();
        if selector.driver == "rtlsdr" {
            apply_rtl_profile(&device, profile)?;
        }
        device.set_sample_rate(Rx, channel, f64::from(rate))?;
        check_cancel(cancel)?;
        tune_rf(&device, selector, channel, freq_hz)?;
        check_cancel(cancel)?;
        let gain_db = configure_gain(&device, selector, channel, &caps, gain)?;
        check_readback(
            "sample rate",
            f64::from(rate),
            device.sample_rate(Rx, channel)?,
        )?;
        check_readback(
            "center frequency",
            freq_hz as f64,
            device.frequency(Rx, channel)?,
        )?;
        check_cancel(cancel)?;
        let stream = Samples::activate(&device, channel, selector, &caps, cancel)?;
        let mut source = Self {
            info: SourceInfo {
                rate_hz: rate,
                rf_center_hz: freq_hz,
                start_utc: OffsetDateTime::now_utc(),
            },
            gain_db,
            stream: Some(stream),
            device,
            channel,
            selector: selector.clone(),
            caps,
            gain,
            interactive: false,
            provenance: CentreProvenance::Verified,
            settling_remaining: if selector.driver == "rtlsdr" {
                rate as usize
            } else {
                0
            },
            next_index: 0,
            first: None,
            last_progress: Instant::now(),
        };
        source.first = Some(source.read_next(cancel)?);
        check_cancel(cancel)?;
        Ok(source)
    }
}

fn tune_rf(
    device: &Device,
    selector: &DeviceDescriptor,
    channel: usize,
    freq_hz: i64,
) -> Result<()> {
    if selector.profile().hf_upconverter && freq_hz < 24_000_000 {
        device.set_component_frequency(Rx, channel, "RF", freq_hz as f64, ())?;
    } else {
        device.set_frequency(Rx, channel, freq_hz as f64, ())?;
    }
    Ok(())
}

impl IqSource for SoapySource {
    fn tuning_capability(&self) -> TuningCapability {
        let ranges = self
            .caps
            .frequencies
            .iter()
            .filter_map(|r| {
                // Integer-Hz controls cannot promise fractional tuner steps.
                if r.step < 0.0
                    || !r.step.is_finite()
                    || r.minimum.is_nan()
                    || r.maximum.is_nan()
                    || (r.step != 0.0 && (r.minimum.fract() != 0.0 || r.step.fract() != 0.0))
                {
                    return None;
                }
                let step_hz = r.step as i64;
                let minimum = r.minimum.ceil() as i64;
                let minimum_hz = if step_hz > 0 && minimum < 1 {
                    // Preserve the advertised step origin when trimming
                    // physically invalid nonpositive HF frequencies.
                    let offset = (1 - i128::from(minimum)).rem_euclid(i128::from(step_hz));
                    if offset == 0 {
                        1
                    } else {
                        1 + (step_hz - offset as i64)
                    }
                } else {
                    minimum.max(1)
                };
                let range = TuningRange {
                    minimum_hz,
                    maximum_hz: r.maximum.floor() as i64,
                    step_hz,
                };
                (range.minimum_hz <= range.maximum_hz).then_some(range)
            })
            .collect();
        if self.selector.driver == "rtlsdr" {
            TuningCapability::Verified(ranges)
        } else {
            // Generic Soapy readback confirms a control value, not necessarily
            // the RF identity of stream buffers. Only RTL uses the qualified
            // fresh-stream + settling policy here.
            TuningCapability::RequestedOnly(ranges)
        }
    }

    fn centre_provenance(&self) -> CentreProvenance {
        self.provenance
    }

    fn set_interactive(&mut self, interactive: bool) {
        self.interactive = interactive;
    }

    fn set_rx_center(&mut self, hz: i64, cancel: &Cancel) -> Result<RetuneOutcome> {
        self.caps.validate(self.info.rate_hz, hz, self.gain)?;
        check_cancel(cancel)?;
        self.first = None;
        self.provenance = CentreProvenance::Requested;
        // Remove old stream ownership before changing RF so a failed readback
        // or activation cannot leak old samples under new labels.
        if let Some(mut stream) = self.stream.take() {
            stream.deactivate()?;
        }
        check_cancel(cancel)?;
        tune_rf(&self.device, &self.selector, self.channel, hz)?;
        check_cancel(cancel)?;
        check_readback(
            "sample rate",
            f64::from(self.info.rate_hz),
            self.device.sample_rate(Rx, self.channel)?,
        )?;
        check_readback(
            "center frequency",
            hz as f64,
            self.device.frequency(Rx, self.channel)?,
        )?;
        check_cancel(cancel)?;
        self.stream = Some(Samples::activate(
            &self.device,
            self.channel,
            &self.selector,
            &self.caps,
            cancel,
        )?);
        self.info.rf_center_hz = hz;
        self.next_index = 0;
        self.settling_remaining = self.info.rate_hz as usize;
        self.last_progress = Instant::now();
        // Consume discontinuities during intentional transition; only the
        // first good retained IQ block establishes the new segment origin.
        let result = loop {
            match self.read_next(cancel) {
                Ok(ReadOutcome::Block(block)) => break Ok(ReadOutcome::Block(block)),
                Ok(ReadOutcome::Gap { .. }) => continue,
                Ok(ReadOutcome::End) => break Err(Cancelled.into()),
                Err(error) => break Err(error),
            }
        };
        match result {
            Ok(first) => self.first = Some(first),
            Err(error) => {
                self.stream = None;
                return Err(error);
            }
        }
        self.provenance = if self.selector.driver == "rtlsdr" {
            CentreProvenance::Verified
        } else {
            CentreProvenance::Requested
        };
        Ok(RetuneOutcome {
            info: self.info,
            provenance: self.provenance,
            discarded_samples: u64::from(self.info.rate_hz),
        })
    }

    fn info(&self) -> SourceInfo {
        self.info
    }
    fn gain_db(&self) -> Option<f64> {
        self.gain_db
    }
    fn is_live(&self) -> bool {
        true
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        match self.read_next(cancel)? {
            ReadOutcome::Block(block) => Ok(Some(block)),
            ReadOutcome::End => Ok(None),
            ReadOutcome::Gap { kind, .. } => {
                Err(format!("Soapy RX discontinuity: {kind:?}").into())
            }
        }
    }

    fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
        if cancel.is_cancelled() {
            return Ok(ReadOutcome::End);
        }
        let max_samples = block_samples(self.info.rate_hz, self.interactive);
        if let Some(first) = self.first.take() {
            return match first {
                ReadOutcome::Block(block) => {
                    let mut pending = Some(block);
                    let block = take_first(&mut pending, max_samples).expect("present first block");
                    self.first = pending.map(ReadOutcome::Block);
                    Ok(ReadOutcome::Block(block))
                }
                other => Ok(other),
            };
        }
        loop {
            if cancel.is_cancelled() {
                return Ok(ReadOutcome::End);
            }
            if self.last_progress.elapsed() >= IDLE_TIMEOUT {
                return Err("Soapy RX idle for 5 seconds without valid IQ".into());
            }
            let read = self
                .stream
                .as_mut()
                .ok_or("Soapy RX stream unavailable after failed centre transition")?
                .read(max_samples);
            if cancel.is_cancelled() {
                return Ok(ReadOutcome::End);
            }
            let (kind, missing_samples) = match read {
                Ok(samples) if samples.is_empty() => continue,
                Ok(samples)
                    if samples
                        .iter()
                        .any(|s| !s.re.is_finite() || !s.im.is_finite()) =>
                {
                    (GapKind::Corruption, Some(samples.len() as u64))
                }
                Ok(mut samples) => {
                    self.last_progress = Instant::now();
                    if self.settling_remaining >= samples.len() {
                        self.settling_remaining -= samples.len();
                        continue;
                    }
                    if self.settling_remaining > 0 {
                        samples.drain(..self.settling_remaining);
                        self.settling_remaining = 0;
                    }
                    if self.next_index == 0 {
                        let ns =
                            samples.len() as i64 * 1_000_000_000 / i64::from(self.info.rate_hz);
                        self.info.start_utc =
                            OffsetDateTime::now_utc() - time::Duration::nanoseconds(ns);
                    }
                    return Ok(ReadOutcome::Block(make_block(
                        &mut self.next_index,
                        samples,
                    )?));
                }
                Err(err) => match err.code {
                    ErrorCode::Timeout => continue,
                    ErrorCode::Overflow => (GapKind::Overflow, None),
                    ErrorCode::Corruption => (GapKind::Corruption, None),
                    _ => return Err(err.into()),
                },
            };
            self.next_index = 0;
            return Ok(ReadOutcome::Gap {
                kind,
                missing_samples,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blog_upconverter_extends_stale_driver_range_only_for_matching_usb_identity() {
        use ReceiverModel::{BlogV4, BlogV4Lite, Other};
        for (driver, manufacturer, product, model, can_tune_hf) in [
            ("rtlsdr", "RTLSDRBlog", "Blog V4", BlogV4, true),
            ("rtlsdr", "RTLSDRBlog", "Blog V4L", BlogV4Lite, true),
            ("rtlsdr", "RTLSDRBlog", "Blog V3", Other, false),
            ("rtlsdr", "Other", "Blog V4", Other, false),
            ("other", "RTLSDRBlog", "Blog V4", Other, false),
        ] {
            let selector = DeviceDescriptor {
                driver: driver.into(),
                serial: String::new(),
                label: "Blog V4".into(),
                args: [
                    ("manufacturer".into(), manufacturer.into()),
                    ("product".into(), product.into()),
                ]
                .into(),
            };
            assert_eq!(
                selector.profile(),
                ReceiverProfile {
                    model,
                    direct_sampling: false,
                    bias_tee: false,
                    hf_upconverter: can_tune_hf
                }
            );
            let mut caps = Capabilities {
                channels: 1,
                formats: vec!["CF32".into()],
                auto_gain: true,
                manual_gain: None,
                frequencies: vec![NumericRange {
                    minimum: 24e6,
                    maximum: 1764e6,
                    step: 0.0,
                }],
                rates: vec![NumericRange {
                    minimum: 900_001.0,
                    maximum: 3_200_000.0,
                    step: 0.0,
                }],
            };
            selector.include_blog_hf(&mut caps.frequencies);
            for center in [14_050_000, 7_050_000] {
                assert_eq!(
                    caps.validate(2_048_000, center, SoapyGain::Auto).is_ok(),
                    can_tune_hf,
                    "{driver} / {manufacturer} / {product}"
                );
            }
            assert!(caps.validate(2_048_000, 100_000, SoapyGain::Auto).is_err());
            assert!(
                caps.validate(2_048_000, 50_000_000, SoapyGain::Auto)
                    .is_ok()
            );
        }
    }
}
