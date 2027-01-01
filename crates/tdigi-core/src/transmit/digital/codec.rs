use crate::{
    Cancel, Result,
    decoder::{Mode, resolve_named_executable, run_decoder},
    text::rtty::{FIGS, LTRS},
};
use std::{f64::consts::TAU, path::Path, process::Command, time::Duration};

unsafe extern "C" {
    fn tdigi_olivia_encode(
        tones: u32,
        width: u32,
        text: *const u8,
        len: u32,
        out: *mut f32,
        capacity: u32,
    ) -> i32;
}

pub(super) fn olivia(tones: u32, width: u32, message: &str) -> Result<Vec<f32>> {
    let mut samples = vec![0.; 60 * 12000];
    // SAFETY: both buffers remain live for this synchronous call. The adapter
    // checks the profile and the remaining capacity before each write.
    let count = unsafe {
        tdigi_olivia_encode(
            tones,
            width,
            message.as_ptr(),
            message.len() as u32,
            samples.as_mut_ptr(),
            samples.len() as u32,
        )
    };
    if count <= 0 || count as usize > samples.len() {
        return Err("Olivia encoder failed or exceeded 60 seconds.".into());
    }
    samples.truncate(count as usize);
    Ok(samples)
}

pub(super) fn rtty(message: &str) -> Result<Vec<f32>> {
    let mut codes = vec![31; 3];
    let mut figures = false;
    let mut after_space = false;
    for ch in message.bytes() {
        let current = if figures { FIGS } else { LTRS };
        if let Some(code) = current.iter().position(|&v| v == ch) {
            // A USOS receiver implicitly leaves FIGS on space. Repeat FIGS
            // before a following figure so both USOS settings read it.
            if figures && after_space && ch != b' ' {
                codes.push(27);
            }
            codes.push(code);
        } else {
            figures = !figures;
            let next = if figures { FIGS } else { LTRS };
            codes.push(if figures { 27 } else { 31 });
            codes.push(
                next.iter()
                    .position(|&v| v == ch)
                    .ok_or("Character unavailable in US ITA2.")?,
            );
        }
        after_space = ch == b' ';
    }
    codes.extend([31; 2]);
    let mut phase = 0.0f64;
    let mut samples = Vec::new();
    let mut emit = |mark: bool, half_bits: usize| {
        let delta = TAU * if mark { 1585. } else { 1415. } / 12000.;
        for _ in 0..half_bits * 132 {
            phase = (phase + delta) % TAU;
            samples.push(phase.sin() as f32);
        }
    };
    emit(true, 10);
    for code in codes {
        emit(false, 2);
        for bit in 0..5 {
            emit(code & (1 << bit) != 0, 2);
        }
        emit(true, 3);
    }
    emit(true, 10);
    Ok(samples)
}

pub(super) fn js8(
    mode: Mode,
    sender: &str,
    message: &str,
    cancel: &Cancel,
) -> Result<Vec<Vec<f32>>> {
    let (_, speed) = mode.js8_speed().ok_or("Expected a JS8 speed.")?;
    let path = std::env::var_os("TDIGI_JS8_ENCODE").unwrap_or_else(|| "tdigi-js8-encode".into());
    let helper = resolve_named_executable("tdigi-js8-encode (TDIGI_JS8_ENCODE)", Path::new(&path))?;
    let dir = tempfile::tempdir()?;
    let mut command = Command::new(&helper);
    command
        .current_dir(dir.path())
        .arg(speed.to_string())
        .args([sender, message]);
    let output = run_decoder(command, &helper, Duration::from_secs(10), cancel)?;
    let mut lines = output.lines();
    if lines.next() != Some("tdigi-js8-encode 2.2.0 1")
        || !(1..=12).contains(&lines.clone().count())
    {
        return Err("Unexpected JS8 encoder response.".into());
    }
    let nsps = match mode {
        Mode::Js8 => 1920,
        Mode::Js8Fast => 1200,
        Mode::Js8Turbo => 600,
        Mode::Js8Slow => 3840,
        _ => unreachable!(),
    };
    let costas = if speed == 0 {
        ["4256130"; 3]
    } else {
        ["0623541", "1502364", "2506413"]
    };
    lines
        .map(|line| {
            if line.len() != 79
                || !line.bytes().all(|v| (b'0'..=b'7').contains(&v))
                || [0, 36, 72]
                    .into_iter()
                    .zip(costas)
                    .any(|(i, pattern)| &line[i..i + 7] != pattern)
            {
                return Err("Invalid JS8 tones or Costas array.".into());
            }
            Ok(gfsk(line.as_bytes(), nsps))
        })
        .collect()
}

// Integrate the Gaussian impulse response once to smooth the frequency
// steps at symbol boundaries. BT=2, tone spacing = symbol rate.
fn gfsk(tones: &[u8], nsps: usize) -> Vec<f32> {
    let sigma = (2.0f64.ln()).sqrt() * nsps as f64 / (2.0 * TAU);
    let mut area = 0.;
    let mut step: Vec<_> = (0..nsps)
        .map(|i| {
            let x = (i as f64 - (nsps - 1) as f64 / 2.) / sigma;
            area += (-x * x / 2.).exp();
            area
        })
        .collect();
    for v in &mut step {
        *v /= area;
    }
    let mut phase = 0.;
    (0..nsps * tones.len())
        .map(|i| {
            let j = i + nsps / 2;
            let k = j / nsps;
            let a = f64::from(tones[k.saturating_sub(1)] - b'0');
            let b = f64::from(tones[k.min(tones.len() - 1)] - b'0');
            let tone = a + (b - a) * step[j % nsps];
            phase = (phase + TAU * (1500. / 12000. + tone / nsps as f64)) % TAU;
            phase.sin() as f32
        })
        .collect()
}
