//! Private test driver for scripts/cw-bench. Keep the production receiver API private.
use super::CwReceiver;
use crate::{
    slice::{AUDIO_RATE_HZ, AudioBlock, UsbSlice},
    source::IqBlock,
};
use num_complex::Complex32;
use std::io::{self, Read};
use time::OffsetDateTime;

fn cpu_ns() -> i64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: t is writable for the duration of the call.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) },
        0
    );
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}

#[test]
#[ignore = "binary f32 input from scripts/cw-bench"]
fn compare() -> crate::Result<()> {
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data)?;
    assert!(!data.is_empty() && data.len().is_multiple_of(4));
    // Real input has equal USB and LSB images. Restore unity USB gain.
    let inputs: Vec<_> = data
        .chunks(240 * 4)
        .enumerate()
        .map(|(i, b)| IqBlock {
            first_index: i as u64 * 240,
            samples: b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| Complex32::new(2. * f32::from_le_bytes(*v), 0.))
                .collect(),
        })
        .collect();
    let t = cpu_ns();
    let mut slice = UsbSlice::new(AUDIO_RATE_HZ, 0)?;
    let mut audio = Vec::new();
    let n = data.len() / 4;
    for b in &inputs {
        if let Some(a) = slice.push(b)? {
            audio.push((b.first_index as usize + b.samples.len(), a));
        }
    }
    if let Some(a) = slice.finish()? {
        audio.push((n, a));
    }
    let slice_ns = cpu_ns() - t;
    assert_eq!(audio.iter().map(|(_, a)| a.mono.len()).sum::<usize>(), n);
    let mut names = ["cw", "vail"];
    if std::env::var_os("VAIL_FIRST").is_some() {
        names.reverse();
    }
    for name in names {
        let blocks: Vec<_> = audio
            .iter()
            .map(|(end, a)| {
                (
                    *end,
                    AudioBlock {
                        mono: a.mono.clone(),
                        ..*a
                    },
                )
            })
            .collect();
        let t = cpu_ns();
        let mut rx = CwReceiver::new(OffsetDateTime::UNIX_EPOCH, name)?;
        let mut output = Vec::new();
        for (end, b) in blocks {
            let events = rx.push(b)?;
            output.extend(events.into_iter().map(|e| (end, e.text)));
        }
        let mut tail = Vec::new();
        rx.finish_replay(&mut tail);
        let flushed = tail.len();
        output.extend(tail.into_iter().map(|e| (n, e.text)));
        drop(rx);
        let ns = cpu_ns() - t;
        println!(
            "\nRESULT {}",
            serde_json::json!([name, slice_ns, ns, output, flushed])
        );
    }
    Ok(())
}
