#[allow(dead_code)]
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

#[test]
fn cat_change_preserves_only_ft4_slots_finished_before_the_read() {
    use tdigi_core::{
        radio::RetuneOutcome,
        source::{IqBlock, IqSource, SourceInfo},
    };

    struct Tracked {
        info: SourceInfo,
        first: Option<IqBlock>,
        crossing: Option<IqBlock>,
    }

    impl IqSource for Tracked {
        fn info(&self) -> SourceInfo {
            self.info
        }
        fn is_audio(&self) -> bool {
            true
        }
        fn tracks_dial(&self) -> bool {
            true
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            Ok(self.first.take().or_else(|| self.crossing.take()))
        }
        fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
            if self.crossing.is_some() || self.info.rf_center_hz == 7_047_500 {
                return Ok(None);
            }
            self.info.rf_center_hz = 7_047_500;
            self.info.start_utc += time::Duration::seconds(15);
            Ok(Some(RetuneOutcome {
                info: self.info,
                provenance: CentreProvenance::Verified,
                discarded_samples: 0,
            }))
        }
    }

    let start = datetime!(2026-12-04 12:00 UTC);
    let slice = Slice {
        name: "ft4".into(),
        mode: Mode::Ft4,
        decoder: "jt9".into(),
        offset_hz: 0,
    };
    let jt9 = support::executable("TDIGI_JT9", "jt9");
    for count in [90_000, 89_999] {
        let mut wav =
            hound::WavReader::new(Cursor::new(include_bytes!("data/ft4-first.wav"))).unwrap();
        let mut first = IqBlock {
            first_index: 0,
            samples: wav
                .samples::<i16>()
                .map(|s| (f32::from(s.unwrap()) / 32768.0).into())
                .collect(),
        };
        first.samples.resize(count, Default::default());
        let source = Tracked {
            info: SourceInfo {
                rate_hz: 12_000,
                rf_center_hz: 14_080_000,
                start_utc: start,
            },
            first: Some(first),
            crossing: Some(IqBlock {
                first_index: count as u64,
                samples: vec![Default::default(); 1024],
            }),
        };
        let session =
            Session::new_multi(Box::new(source), std::slice::from_ref(&slice), &jt9).unwrap();
        let mut messages = Vec::new();
        let stats = session
            .run(&Cancel::new(), |d| {
                messages.push((d.slot_utc, d.dial_hz, d.message))
            })
            .unwrap();
        if count == 90_000 {
            assert_eq!(messages, [(start, 14_080_000, "CQ K2ABC FN31".to_owned())]);
        } else {
            assert!(messages.is_empty());
        }
        assert_eq!(stats.captured_samples, count as u64);
        assert_eq!(stats.slots_dropped, 0);
        assert_eq!(stats.slots_failed_by_slice["ft4"], 0);
    }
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
