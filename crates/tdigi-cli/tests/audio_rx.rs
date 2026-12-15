#[path = "support/tool.rs"]
mod support;

use std::io::Cursor;
use tdigi_core::{
    Cancel, Result, Session,
    config::Slice,
    decoder::Mode,
    radio::{
        CentreProvenance,
        audio::AudioDecodeSource,
        interfaces::{AudioBlock, AudioSource, ReceiverId},
        multichannel::{ChannelEvent, ChannelIdentity, DecodeChannel, run_channels},
    },
    session::SessionEvent,
};
use time::macros::datetime;

struct FixtureAudio {
    samples: Vec<f32>,
    position: usize,
}

#[test]
fn two_audio_receivers_decode_independent_bands() {
    let mut wav = hound::WavReader::new(Cursor::new(include_bytes!("data/ft4-first.wav"))).unwrap();
    let mut samples: Vec<f32> = wav
        .samples::<i16>()
        .map(|sample| f32::from(sample.unwrap()) / 32768.0)
        .collect();
    samples.resize(90_000, 0.0);
    let decoder = support::executable("TDIGI_JT9", "jt9");
    let channels = [("main", 14_080_000), ("sub", 7_047_500)]
        .into_iter()
        .map(|(receiver, dial)| {
            let audio = FixtureAudio {
                samples: samples.clone(),
                position: 0,
            };
            let source = AudioDecodeSource::new(
                Box::new(audio),
                dial,
                datetime!(2026-12-04 12:00 UTC),
                CentreProvenance::Verified,
                false,
            )
            .unwrap();
            let slice = Slice {
                name: format!("{receiver}:ft4"),
                mode: Mode::Ft4,
                decoder: "jt9".into(),
                offset_hz: 0,
            };
            let session = Session::new_multi(Box::new(source), &[slice], &decoder).unwrap();
            DecodeChannel {
                identity: ChannelIdentity {
                    radio_id: "ic7760".into(),
                    receiver_id: ReceiverId(receiver.into()),
                    channel_id: receiver.into(),
                },
                session,
            }
        })
        .collect();
    let mut records = Vec::new();
    run_channels(channels, &Cancel::new(), |event| match event {
        ChannelEvent::Event {
            identity,
            event: SessionEvent::Decode(tdigi_core::session::ReceiveRecord::Digital(record)),
        } => records.push((identity.receiver_id.0, record)),
        ChannelEvent::Finished {
            result: Err(error), ..
        } => panic!("receiver failed: {error}"),
        _ => {}
    })
    .unwrap();
    assert!(records.iter().any(|(receiver, record)| receiver == "main"
        && record.dial_hz == 14_080_000
        && record.message == "CQ K2ABC FN31"));
    assert!(records.iter().any(|(receiver, record)| receiver == "sub"
        && record.dial_hz == 7_047_500
        && record.message == "CQ K2ABC FN31"));
}

impl AudioSource for FixtureAudio {
    fn rate_hz(&self) -> u32 {
        12_000
    }
    fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>> {
        if cancel.is_cancelled() || self.position == self.samples.len() {
            return Ok(None);
        }
        let first = self.position;
        self.position = (first + 1_379).min(self.samples.len());
        Ok(Some(AudioBlock {
            first_index: first as u64,
            samples: self.samples[first..self.position].to_vec(),
        }))
    }
}

#[test]
fn ft4_audio_source_reaches_the_real_decoder() {
    let mut wav = hound::WavReader::new(Cursor::new(include_bytes!("data/ft4-first.wav"))).unwrap();
    let mut samples: Vec<f32> = wav
        .samples::<i16>()
        .map(|sample| f32::from(sample.unwrap()) / 32768.0)
        .collect();
    samples.resize(90_000, 0.0);
    let audio = FixtureAudio {
        samples,
        position: 0,
    };
    let source = AudioDecodeSource::new(
        Box::new(audio),
        14_080_000,
        datetime!(2026-12-04 12:00 UTC),
        CentreProvenance::Verified,
        false,
    )
    .unwrap();
    let slice = Slice {
        name: "ft4".into(),
        mode: Mode::Ft4,
        decoder: "jt9".into(),
        offset_hz: 0,
    };
    let decoder = support::executable("TDIGI_JT9", "jt9");
    let session = Session::new_multi(Box::new(source), &[slice], &decoder).unwrap();
    let mut records = Vec::new();
    session
        .run_observed(
            &Cancel::new(),
            |record| records.push(record),
            |diagnostic| panic!("unexpected diagnostic: {diagnostic:?}"),
            Some(&mut |_, _| panic!("audio must not produce an IQ spectrum")),
        )
        .unwrap();
    assert!(
        records
            .iter()
            .any(|record| record.message == "CQ K2ABC FN31"
                && record.dial_hz == 14_080_000
                && record.df_hz.abs_diff(1_500) <= 4),
        "{records:?}"
    );
}
