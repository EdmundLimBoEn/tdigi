use super::*;
use std::{collections::VecDeque, time::Duration};

// Independent transcripts use literal bytes, including the direction of
// each address. Do not use the production encoder to supply the peer.
#[derive(Default)]
struct Wire {
    requests: Vec<Vec<u8>>,
    input: VecDeque<u8>,
}

impl Wire {
    fn reply(&mut self, body: &[u8]) {
        self.input.extend([0xfe, 0xfe, 0xe0, 0xa4]);
        self.input.extend(body);
        self.input.push_back(0xfd);
    }
}

impl Transport for Wire {
    fn idle_clock(start: Instant) -> impl FnMut() -> Instant {
        crate::radio::icom::simulated_idle_clock(start)
    }

    fn write_frame(&mut self, bytes: &[u8], _: Instant) -> Result<()> {
        self.requests.push(bytes.to_vec());
        Ok(())
    }

    fn read_byte(&mut self, _: Instant) -> Result<Option<u8>> {
        self.input
            .pop_front()
            .map(Some)
            .ok_or_else(|| "peer closed".into())
    }
}

#[test]
fn echo_broadcast_other_devices_and_wrong_prefix_do_not_complete_a_read() {
    let mut wire = Wire::default();
    wire.input.extend([0xab, 0xfe, 0xfe, 0x94, 0xe0, 3, 0xfd]);
    wire.input
        .extend([0xfe, 0xfe, 0, 0x94, 0, 0, 0x40, 7, 7, 0, 0xfd]);
    wire.input.extend([0xfe, 0xfe, 0xe0, 0xa4, 0xfa, 0xfd]);
    wire.input
        .extend([0xfe, 0xfe, 0xe1, 0x94, 3, 0, 0x40, 7, 7, 0, 0xfd]);
    wire.input.extend([0xfe, 0xfe, 0xe0, 0x94, 4, 1, 2, 0xfd]);
    wire.input
        .extend([0xfe, 0xfe, 0xfe, 0xe0, 0x94, 3, 0, 0x40, 7, 0x14, 0, 0xfd]);
    let mut radio = Ic705::new(wire, 0x94).unwrap();
    assert_eq!(radio.frequency().unwrap(), 14_074_000);
    assert_eq!(
        radio.bus.transport.requests,
        [[0xfe, 0xfe, 0x94, 0xe0, 0x03, 0xfd]]
    );
    let broadcast = radio.next_broadcast().unwrap();
    assert_eq!((broadcast.to, broadcast.from), (0, 0x94));
    assert_eq!(broadcast.body, [0, 0, 0x40, 0x07, 7, 0]);
}

#[test]
fn model_query_uses_configured_address_and_checks_the_transceiver_id() {
    let mut wire = Wire::default();
    // Echo, another radio identifying itself as a 705, then the addressed radio.
    wire.input.extend([0xfe, 0xfe, 0x94, 0xe0, 0x19, 0, 0xfd]);
    wire.reply(&[0x19, 0, 0xa4]);
    wire.input
        .extend([0xfe, 0xfe, 0xe0, 0x94, 0x19, 0, 0xa4, 0xfd]);
    wire.input
        .extend([0xfe, 0xfe, 0xe0, 0x94, 3, 0, 0x40, 7, 0x14, 0, 0xfd]);

    let mut radio = Ic705::new_verified(wire, 0x94).unwrap();
    assert_eq!(radio.frequency().unwrap(), 14_074_000);
    assert_eq!(
        radio.bus.transport.requests,
        [
            vec![0xfe, 0xfe, 0x94, 0xe0, 0x19, 0, 0xfd],
            vec![0xfe, 0xfe, 0x94, 0xe0, 0x03, 0xfd],
        ]
    );
}

#[test]
fn model_query_requires_one_matching_id_from_the_requested_radio() {
    for body in [
        &[0x19, 0, 0xb2][..],
        &[0x19, 0],
        &[0x19, 0, 0xa4, 0],
        &[0xfa],
    ] {
        let mut wire = Wire::default();
        wire.reply(body);
        wire.reply(&[0x19, 0, 0xa4]);
        assert!(Ic705::new_verified(wire, 0xa4).is_err(), "{body:x?}");
    }
    let mut foreign = Wire::default();
    foreign.reply(&[0x19, 0, 0xa4]);
    foreign
        .input
        .extend([0xfe, 0xfe, 0xe0, 0xb2, 0x19, 0, 0xb2, 0xfd]);
    assert!(Ic705::new_verified(foreign, 0xb2).is_err());
}

#[test]
fn reads_selected_vfo_split_power_transmit_status_and_raw_meters() {
    let mut wire = Wire::default();
    wire.reply(&[0x26, 1, 3, 0, 3]);
    wire.reply(&[0x26, 0, 1, 1, 2]);
    wire.reply(&[0x25, 0, 0x00, 0x40, 0x17, 0x44, 0x01]);
    wire.reply(&[0x0f, 1]);
    wire.reply(&[0x14, 0x0a, 0x02, 0x55]);
    wire.reply(&[0x1c, 0, 0]);
    wire.reply(&[0x15, 2, 1, 0x20]);
    wire.reply(&[0x15, 0x11, 0, 0x42]);
    wire.reply(&[0x15, 0x12, 0, 0x48]);
    wire.reply(&[0x15, 0x13, 0, 0x07]);
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    assert_eq!(
        radio.state().unwrap(),
        RigState {
            frequency_hz: 144_174_000,
            mode: "USB".into(),
            split: true,
            power: Some(PowerSetting::Native {
                value: 255,
                maximum: 255
            }),
            ptt: Some(false),
        }
    );
    let selected = ReceiverId(SELECTED.into());
    assert_eq!(
        radio.meters(&selected).unwrap(),
        Meters {
            signal: Some(120),
            power: Some(42),
            swr: Some(48),
            alc: Some(7),
        }
    );
    assert_eq!(
        radio.bus.transport.requests[4],
        [0xfe, 0xfe, 0xa4, 0xe0, 0x1c, 0, 0xfd]
    );
}

#[test]
fn transceive_mode_changes_cannot_pair_an_old_mode_with_a_new_frequency() {
    let selected = ReceiverId(SELECTED.into());
    for (destination, mode) in [
        (0, &[1, 5, 3][..]), // FM
        (0xe0, &[1, 1, 3]),  // USB with a different filter
        (0, &[1, 1]),        // omitted filter means FIL1
        (0, &[1, 5, 3, 0]),
    ] {
        let mut wire = Wire::default();
        wire.reply(&[0x26, 0, 1, 1, 2]);
        wire.input.extend([0xfe, 0xfe, destination, 0xa4]);
        wire.input.extend(mode);
        wire.input.push_back(0xfd);
        wire.input
            .extend([0xfe, 0xfe, 0, 0xa4, 0, 0, 0, 0x50, 0x45, 1, 0xfd]);
        wire.reply(&[0x25, 0, 0, 0, 0x50, 0x45, 1]);
        wire.reply(&[0x26, 0, 5, 0, 3]);
        wire.reply(&[0x25, 0, 0, 0, 0x50, 0x45, 1]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        assert!(radio.receiver_state(&selected).is_err(), "{mode:?}");
        assert_eq!(radio.next_broadcast().unwrap().body, mode);
        assert_eq!(
            radio.next_broadcast().unwrap().body,
            [0, 0, 0, 0x50, 0x45, 1]
        );
        assert!(radio.next_broadcast().is_none());
        let updated = radio.receiver_state(&selected).unwrap();
        assert_eq!(updated.frequency_hz, 145_500_000);
        assert_eq!(updated.mode, "FM");
        assert_eq!(updated.filter, Some(3));
    }
}

#[test]
fn transceive_traffic_only_affects_readings_it_can_contradict() {
    let mut wire = Wire::default();
    wire.input.extend([0xfe, 0xfe, 0, 0xa4, 1, 5, 3, 0xfd]); // before mode reply
    wire.reply(&[0x26, 0, 1, 1, 1]);
    wire.input.extend([0xfe, 0xfe, 0, 0x94, 1, 5, 3, 0xfd]); // other radio
    wire.input.extend([0xfe, 0xfe, 0xe1, 0xa4, 1, 5, 3, 0xfd]);
    wire.reply(&[1, 1]);
    wire.reply(&[0, 0, 0x40, 7, 0x14, 0]);
    wire.reply(&[0x25, 0, 0, 0x40, 7, 0x14, 0]);
    wire.reply(&[0x26, 1, 3, 0, 1]);
    wire.reply(&[1, 5, 3]);
    wire.reply(&[0x25, 1, 0, 0x40, 7, 7, 0]);
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    let a = radio.receiver_state(&ReceiverId(SELECTED.into())).unwrap();
    assert_eq!(a.mode, "USB");
    assert_eq!(a.frequency_hz, 14_074_000);
    let b = radio
        .receiver_state(&ReceiverId(UNSELECTED.into()))
        .unwrap();
    assert_eq!(b.mode, "CW");
    assert_eq!(b.frequency_hz, 7_074_000);
    assert_eq!(std::iter::from_fn(|| radio.next_broadcast()).count(), 6);
}

#[test]
fn transceive_during_rig_queries_invalidates_the_earlier_dial_or_mode() {
    for (body, ok) in [
        (&[0, 0, 0, 0x50, 0x45, 1][..], false),
        (&[0, 0, 0x40, 7, 0x14, 0], true),
        (&[1, 1, 2], true),
        (&[1, 5, 3], false),
    ] {
        let mut wire = Wire::default();
        wire.reply(&[0x26, 0, 1, 1, 2]);
        wire.reply(&[0x25, 0, 0, 0x40, 7, 0x14, 0]);
        wire.reply(&[0x0f, 0]);
        wire.reply(&[0x14, 0x0a, 2, 0x55]);
        wire.reply(body);
        wire.reply(&[0x1c, 0, 0]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        assert_eq!(radio.state().is_ok(), ok, "{body:?}");
        assert_eq!(radio.next_broadcast().unwrap().body, body);
    }
}

#[test]
fn transceive_after_queue_wrap_cannot_hide_a_change() {
    for count in [255, 256] {
        let mut wire = Wire::default();
        wire.reply(&[0x26, 0, 1, 1, 2]);
        wire.reply(&[1, 5, 3]);
        for _ in 0..count {
            wire.reply(&[1, 1, 2]);
        }
        wire.reply(&[0x25, 0, 0, 0x40, 7, 0x14, 0]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        assert!(radio.receiver_state(&ReceiverId(SELECTED.into())).is_err());
        assert_eq!(std::iter::from_fn(|| radio.next_broadcast()).count(), 256);
    }
}

#[test]
fn unselected_vfo_uses_single_data_flag_and_five_byte_frequency() {
    let mut wire = Wire::default();
    wire.reply(&[0x26, 1, 1, 1, 2]);
    wire.reply(&[0x25, 1, 0, 0x40, 0x07, 7, 0]);
    wire.reply(&[0xfb]);
    wire.reply(&[0xfb]);
    wire.reply(&[0x26, 1, 0x17, 0, 3]);
    wire.reply(&[0x25, 1, 0, 0, 0, 0x33, 4]);
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    let other = ReceiverId(UNSELECTED.into());
    let mut state = radio.receiver_state(&other).unwrap();
    assert_eq!(
        (state.frequency_hz, state.data_mode, state.filter),
        (7_074_000, Some(DataMode::Data1), Some(2))
    );
    state.mode = "DV".into();
    state.filter = Some(3);
    state.data_mode = Some(DataMode::Off);
    state.frequency_hz = 433_000_000;
    radio.set_receiver_mode(&other, &state).unwrap();
    radio
        .set_receiver_frequency(&other, state.frequency_hz)
        .unwrap();
    assert_eq!(radio.receiver_state(&other).unwrap(), state);
    let commands = &radio.bus.transport.requests;
    assert_eq!(
        commands[2],
        [0xfe, 0xfe, 0xa4, 0xe0, 0x26, 1, 0x17, 0, 3, 0xfd]
    );
    assert_eq!(
        commands[3],
        [0xfe, 0xfe, 0xa4, 0xe0, 0x25, 1, 0, 0, 0, 0x33, 4, 0xfd]
    );
}

#[test]
fn vfo_mode_defaults_apply_only_when_both_fields_are_omitted() {
    let selected = ReceiverId(SELECTED.into());
    let other = ReceiverId(UNSELECTED.into());
    let mut wire = Wire::default();
    wire.reply(&[0xfa]);
    wire.reply(&[0xfb]);
    wire.reply(&[0xfb]);
    wire.reply(&[0x26, 1, 1, 0, 2]);
    wire.reply(&[0x25, 1, 0, 0x40, 7, 0x14, 0]);
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    let mut state = ReceiverState {
        frequency_hz: 14_074_000,
        mode: "USB".into(),
        data_mode: None,
        filter: None,
    };
    for (data_mode, filter) in [(Some(DataMode::Data1), None), (None, Some(2))] {
        let partial = ReceiverState {
            data_mode,
            filter,
            ..state.clone()
        };
        assert!(radio.set_receiver_mode(&other, &partial).is_err());
    }
    assert!(radio.bus.transport.requests.is_empty());
    // DR can reject a write to the unselected VFO. A later request still
    // needs its own acknowledgement.
    assert!(radio.set_receiver_mode(&other, &state).is_err());
    radio.set_receiver_mode(&other, &state).unwrap();
    state.mode = "CW-R".into();
    radio.set_receiver_mode(&selected, &state).unwrap();
    assert_eq!(
        radio.bus.transport.requests,
        [
            [0xfe, 0xfe, 0xa4, 0xe0, 0x26, 1, 1, 0xfd],
            [0xfe, 0xfe, 0xa4, 0xe0, 0x26, 1, 1, 0xfd],
            [0xfe, 0xfe, 0xa4, 0xe0, 0x26, 0, 7, 0xfd],
        ]
    );
    let readback = radio.receiver_state(&other).unwrap();
    assert_eq!(readback.mode, "USB");
    assert_eq!(readback.data_mode, Some(DataMode::Off));
    assert_eq!(readback.filter, Some(2));
    assert_eq!(readback.frequency_hz, 14_074_000);
}

#[test]
fn vfo_mode_readback_requires_both_fields() {
    for body in [&[0x26, 1, 1][..], &[0x26, 1, 1, 0]] {
        let mut wire = Wire::default();
        wire.reply(body);
        wire.reply(&[0x25, 1, 0, 0x40, 7, 0x14, 0]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        assert!(
            radio
                .receiver_state(&ReceiverId(UNSELECTED.into()))
                .is_err()
        );
        assert!(radio.frequency().is_err());
        assert_eq!(radio.bus.transport.requests.len(), 1);
    }
}

#[test]
fn truncated_echo_cannot_hide_a_mode_change_between_queries() {
    let selected = ReceiverId(SELECTED.into());
    for destination in [0, 0xe0] {
        let mut wire = Wire::default();
        wire.reply(&[0x26, 0, 1, 1, 2]); // USB-D, FIL2
        wire.input.extend([0xfe, 0xfe, 0xa4, 0xe0, 0x25, 0]); // echo without FD
        wire.input
            .extend([0xfe, 0xfe, destination, 0xa4, 1, 5, 3, 0xfd]); // FM, FIL3
        wire.reply(&[0x25, 0, 0, 0, 0x50, 0x45, 1]);
        wire.reply(&[0x26, 0, 5, 0, 3]);
        wire.reply(&[0x25, 0, 0, 0, 0x50, 0x45, 1]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        let error = radio.receiver_state(&selected).unwrap_err();
        assert!(error.to_string().contains("may have changed"));
        let fresh = radio.receiver_state(&selected).unwrap();
        assert_eq!(
            (fresh.frequency_hz, fresh.mode.as_str(), fresh.filter),
            (145_500_000, "FM", Some(3))
        );
    }
}

#[test]
fn truncated_traffic_cannot_hide_a_change_during_a_rig_snapshot() {
    for (destination, source, command, ambiguous) in [
        (0, 0x94, 0, false),
        (0xe1, 0xa4, 0, false),
        (0, 0xa4, 0x15, false),
        (0, 0xa4, 0, true),
        (0xe0, 0xa4, 0, true),
    ] {
        for padding in [0, 4095, 4096, 5000] {
            let mut wire = Wire::default();
            wire.reply(&[0x26, 0, 1, 1, 2]);
            wire.reply(&[0x25, 0, 0, 0x40, 7, 0x14, 0]);
            wire.reply(&[0x0f, 0]);
            wire.reply(&[0x14, 0x0a, 2, 0x55]);
            wire.input.extend([0xfe, 0xfe, 0x94, 0xe0, 0x19]);
            wire.input.extend(std::iter::repeat_n(0, padding));
            wire.input.extend([
                0xfe,
                0xfe,
                destination,
                source,
                command,
                0,
                0,
                0x50,
                0x45,
                1,
                0xfd,
            ]);
            wire.reply(&[0x1c, 0, 0]);
            let mut radio = Ic705::new(wire, ADDRESS).unwrap();
            let state = radio.state();
            if ambiguous {
                assert!(state.unwrap_err().to_string().contains("may have changed"));
            } else {
                assert_eq!(state.unwrap().frequency_hz, 14_074_000);
            }
        }
    }
}

#[test]
fn truncated_header_must_not_hide_a_rejected_split_change() {
    let mut wire = Wire::default();
    wire.input.extend([0xfe, 0xfe, 0xe0]);
    wire.reply(&[0xfa]);
    wire.reply(&[0xfb]);
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    assert!(radio.set_split(true).is_err());
    assert!(radio.set_split(false).is_err());
    assert_eq!(radio.bus.transport.requests.len(), 1);
}

#[test]
fn malformed_status_cannot_be_followed_by_a_successful_ack_or_read() {
    for status in [0xfa, 0xfb] {
        for extra in (0..=255).filter(|b| !matches!(b, 0xfc | 0xfd)) {
            for read in [false, true] {
                let mut wire = Wire::default();
                wire.reply(&[status, extra]);
                let late: &[u8] = if read {
                    &[3, 0, 0x40, 7, 7, 0]
                } else {
                    &[0xfb]
                };
                wire.reply(late);
                let mut radio = Ic705::new(wire, ADDRESS).unwrap();
                let result = if read {
                    radio.frequency().map(|_| ())
                } else {
                    radio.set_split(true)
                };
                assert!(
                    result.is_err(),
                    "accepted {status:x} {extra:x}, read={read}"
                );
                assert!(radio.set_split(false).is_err());
                assert_eq!(radio.bus.transport.requests.len(), 1);
                assert_eq!(radio.bus.transport.input.len(), late.len() + 6);
            }
        }
    }
}

#[test]
fn malformed_status_from_another_exchange_does_not_interrupt_a_read() {
    let mut wire = Wire::default();
    wire.input.extend([0xfe, 0xfe, 0xe0, 0xb2, 0xfa, 0, 0xfd]);
    wire.input.extend([0xfe, 0xfe, 0xe1, 0xa4, 0xfb, 0, 0xfd]);
    wire.reply(&[3, 0, 0x40, 7, 7, 0]);
    wire.reply(&[0xfb]);
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    assert_eq!(radio.frequency().unwrap(), 7_074_000);
    radio.set_split(true).unwrap();
    assert_eq!(radio.next_broadcast().unwrap().from, 0xb2);
    assert_eq!(radio.next_broadcast().unwrap().to, 0xe1);
}

#[test]
fn rejected_set_does_not_poison_following_reads_or_accept_foreign_ack() {
    let mut wire = Wire::default();
    wire.input.extend([0xfe, 0xfe, 0xe0, 0xb2, 0xfb, 0xfd]);
    wire.reply(&[0xfa]);
    wire.reply(&[0x03, 0, 0x40, 7, 7, 0]);
    wire.reply(&[0xfb]);
    wire.reply(&[0xfb]);
    wire.reply(&[0xfb]);
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    assert!(
        radio
            .set_frequency(14_074_000)
            .unwrap_err()
            .to_string()
            .contains("rejected")
    );
    assert_eq!(radio.frequency().unwrap(), 7_074_000);
    radio.set_mode("WFM").unwrap();
    radio.set_split(false).unwrap();
    radio
        .set_power(PowerSetting::Native {
            value: 128,
            maximum: 255,
        })
        .unwrap();
    let sent = &radio.bus.transport.requests;
    assert_eq!(
        sent[0],
        [0xfe, 0xfe, 0xa4, 0xe0, 5, 0, 0x40, 7, 0x14, 0, 0xfd]
    );
    assert_eq!(sent[2], [0xfe, 0xfe, 0xa4, 0xe0, 6, 6, 0xfd]);
    assert_eq!(sent[3], [0xfe, 0xfe, 0xa4, 0xe0, 0x0f, 0, 0xfd]);
    assert_eq!(sent[4], [0xfe, 0xfe, 0xa4, 0xe0, 0x14, 0x0a, 1, 0x28, 0xfd]);
}

#[test]
fn rejects_other_model_settings_before_writing() {
    for address in [0, 0xe0, 0xfc, 0xfd, 0xfe, 0xff] {
        assert!(Ic705::new(Wire::default(), address).is_err());
    }
    let mut radio = Ic705::new(Wire::default(), ADDRESS).unwrap();
    let selected = ReceiverId(SELECTED.into());
    for (mode, data_mode, filter) in [
        ("PSK", DataMode::Off, 1),
        ("USB", DataMode::Data2, 2),
        ("USB", DataMode::Data3, 3),
        ("USB", DataMode::Off, 0),
        ("AM", DataMode::Off, 4),
    ] {
        let state = ReceiverState {
            frequency_hz: 7_074_000,
            mode: mode.into(),
            data_mode: Some(data_mode),
            filter: Some(filter),
        };
        assert!(radio.set_receiver_mode(&selected, &state).is_err());
    }
    assert!(radio.set_frequency(0).is_err());
    assert!(radio.set_frequency(10_000_000_000).is_err());
    assert!(radio.set_power(PowerSetting::Milliwatts(10)).is_err());
    assert!(radio.receiver_state(&ReceiverId("sub".into())).is_err());
    assert!(radio.meters(&ReceiverId(UNSELECTED.into())).is_err());
    assert!(radio.bus.transport.requests.is_empty());
}

#[test]
fn receive_limits_apply_to_dial_and_vfo_reads_and_writes() {
    let vfo = ReceiverId(UNSELECTED.into());
    for (hz, bcd, supported) in [
        (0, [0; 5], false),
        (29_999, [0x99, 0x99, 2, 0, 0], false),
        (30_000, [0, 0, 3, 0, 0], true),
        (199_999_999, [0x99, 0x99, 0x99, 0x99, 1], true),
        (200_000_000, [0, 0, 0, 0, 2], false),
        (399_999_999, [0x99, 0x99, 0x99, 0x99, 3], false),
        (400_000_000, [0, 0, 0, 0, 4], true),
        (470_000_000, [0, 0, 0, 0x70, 4], true),
        (470_000_001, [1, 0, 0, 0x70, 4], false),
        (500_000_000, [0, 0, 0, 0, 5], false),
        (9_999_999_999, [0x99; 5], false),
    ] {
        let mut wire = Wire::default();
        wire.reply(&[0xfb]);
        wire.reply(&[0xfb]);
        let mut writer = Ic705::new(wire, ADDRESS).unwrap();
        assert_eq!(writer.set_frequency(hz).is_ok(), supported, "{hz}");
        assert_eq!(
            writer.set_receiver_frequency(&vfo, hz).is_ok(),
            supported,
            "{hz}"
        );
        let requests = &writer.bus.transport.requests;
        if supported {
            assert_eq!(&requests[0][4..10], [&[5][..], &bcd].concat());
            assert_eq!(&requests[1][4..11], [&[0x25, 1][..], &bcd].concat());
        } else {
            assert!(requests.is_empty(), "{hz}");
        }

        let mut dial = Wire::default();
        dial.reply(&[&[3][..], &bcd].concat());
        let mut other = Wire::default();
        other.reply(&[0x26, 1, 1, 0, 2]);
        other.reply(&[&[0x25, 1][..], &bcd].concat());
        let expected = supported.then_some(hz);
        assert_eq!(
            Ic705::new(dial, ADDRESS).unwrap().frequency().ok(),
            expected
        );
        let state = Ic705::new(other, ADDRESS).unwrap().receiver_state(&vfo);
        assert_eq!(state.ok().map(|s| s.frequency_hz), expected);
    }
}

#[test]
fn a_malformed_matching_reply_cannot_shift_an_answer_into_the_next_transaction() {
    for bytes in [&[3][..], &[3, 0xfa, 0x40, 7, 7, 0], &[3, 0, 0, 0, 0, 5]] {
        let mut wire = Wire::default();
        wire.reply(bytes);
        wire.reply(&[3, 0, 0x40, 7, 7, 0]);
        wire.reply(&[3, 0, 0x40, 7, 0x14, 0]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        assert!(radio.frequency().is_err());
        assert!(
            radio.frequency().is_err(),
            "stale frequency after {bytes:x?}"
        );
        assert_eq!(radio.bus.transport.requests.len(), 1);
    }
    for (bad, late) in [
        (&[0x1c, 0, 2][..], &[0x1c, 0, 0][..]),
        (&[0x26, 0, 1, 0, 4], &[0x26, 0, 1, 0, 1]),
        (&[0x26, 0, 3, 1, 2], &[0x26, 0, 3, 0, 2]),
        (&[0x15, 2, 2, 0x56], &[0x15, 2, 1, 0]),
    ] {
        let mut wire = Wire::default();
        wire.reply(bad);
        wire.reply(late);
        if bad[0] == 0x26 {
            wire.reply(&[0x25, 0, 0, 0x40, 7, 0x14, 0]);
        }
        wire.reply(&[0xfb]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        let selected = ReceiverId(SELECTED.into());
        match bad[0] {
            0x1c => assert!(radio.tx_active().is_err()),
            0x26 => assert!(radio.receiver_state(&selected).is_err()),
            _ => assert!(radio.meters(&selected).is_err()),
        }
        assert!(radio.set_mode("USB").is_err());
        assert_eq!(radio.bus.transport.requests.len(), 1);
    }
}

#[test]
fn oversized_dial_reply_cannot_be_replaced_by_a_later_frequency() {
    // With addresses and command, these are just inside, at and over the parser limit.
    for count in [4092, 4093, 4094, 8192] {
        let mut wire = Wire::default();
        let mut bad = vec![0x03];
        bad.extend(std::iter::repeat_n(0, count));
        wire.reply(&bad);
        wire.reply(&[3, 0, 0x40, 7, 7, 0]);
        wire.reply(&[3, 0, 0x40, 7, 0x14, 0]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        let result = radio.frequency();
        assert!(
            result.is_err(),
            "accepted {result:?} after {count} data bytes"
        );
        assert!(radio.frequency().is_err());
        assert_eq!(radio.bus.transport.requests.len(), 1);
    }
}

#[test]
fn wfm_has_one_fixed_filter_on_either_vfo() {
    let mut wire = Wire::default();
    // Read WFM on the unselected VFO, then copy it to the selected VFO.
    wire.reply(&[0x26, 1, 0x06, 0, 1]);
    wire.reply(&[0x25, 1, 0, 0, 0, 0, 1]);
    wire.reply(&[0xfb]);
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    let selected = ReceiverId(SELECTED.into());
    let mut state = radio
        .receiver_state(&ReceiverId(UNSELECTED.into()))
        .unwrap();
    assert_eq!(state.frequency_hz, 100_000_000);
    assert_eq!(state.mode, "WFM");
    assert_eq!(state.filter, Some(1));
    for filter in [2, 3] {
        state.filter = Some(filter);
        assert!(radio.set_receiver_mode(&selected, &state).is_err());
    }
    state.filter = Some(1);
    radio.set_receiver_mode(&selected, &state).unwrap();
    assert_eq!(radio.bus.transport.requests.len(), 3);
    assert_eq!(
        radio.bus.transport.requests[2],
        [0xfe, 0xfe, 0xa4, 0xe0, 0x26, 0, 0x06, 0, 1, 0xfd]
    );
}

#[test]
fn an_impossible_wfm_filter_invalidates_the_reply_before_reading_the_dial() {
    for filter in [2, 3] {
        let mut wire = Wire::default();
        wire.reply(&[0x26, 0, 0x06, 0, filter]);
        wire.reply(&[0x25, 0, 0, 0, 0, 0, 1]);
        wire.reply(&[0x03, 0, 0, 0, 0, 1]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        assert!(radio.receiver_state(&ReceiverId(SELECTED.into())).is_err());
        assert!(radio.frequency().is_err());
        assert_eq!(radio.bus.transport.requests.len(), 1);
    }
}

#[test]
fn dr_rejections_on_the_unselected_vfo_leave_selected_fm_available() {
    let mut wire = Wire::default();
    wire.reply(&[0xfa]);
    wire.reply(&[0xfa]);
    wire.reply(&[0x26, 0, 0x05, 0, 3]);
    wire.reply(&[0x25, 0, 0, 0, 0x50, 0x45, 1]);
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    let other = ReceiverId(UNSELECTED.into());
    assert!(radio.receiver_state(&other).is_err());
    assert!(radio.set_receiver_frequency(&other, 145_500_000).is_err());
    let fm = radio.receiver_state(&ReceiverId(SELECTED.into())).unwrap();
    assert_eq!(fm.mode, "FM");
    assert_eq!(fm.frequency_hz, 145_500_000);
    assert_eq!(fm.filter, Some(3));
}

#[test]
fn data_mode_is_only_selectable_for_ssb_am_and_fm() {
    let mut wire = Wire::default();
    for _ in 0..10 {
        wire.reply(&[0xfb]);
    }
    let mut radio = Ic705::new(wire, ADDRESS).unwrap();
    for mode in [
        "LSB", "USB", "AM", "FM", "CW", "CW-R", "RTTY", "RTTY-R", "WFM", "DV",
    ] {
        let state = ReceiverState {
            frequency_hz: 14_074_000,
            mode: mode.into(),
            data_mode: Some(DataMode::Data1),
            filter: Some(2),
        };
        let set = radio.set_receiver_mode(&ReceiverId(SELECTED.into()), &state);
        assert_eq!(set.is_ok(), matches!(mode, "LSB" | "USB" | "AM" | "FM"));
    }
    assert_eq!(radio.bus.transport.requests.len(), 4);
}

#[test]
fn corrupt_responses_cannot_turn_into_station_state() {
    for len in [0, 1, 2, 3, 4, 6, 128] {
        let mut wire = Wire::default();
        let mut reply = vec![0x03];
        reply.resize(len + 1, 0);
        wire.reply(&reply);
        assert!(Ic705::new(wire, ADDRESS).unwrap().frequency().is_err());
    }
    for index in 1..=5 {
        for byte in 0..=255 {
            if byte >> 4 <= 9 && byte & 15 <= 9 {
                continue;
            }
            let mut wire = Wire::default();
            let mut reply = [0x03, 0, 0x40, 7, 0x14, 0];
            reply[index] = byte;
            wire.reply(&reply);
            assert!(
                Ic705::new(wire, ADDRESS).unwrap().frequency().is_err(),
                "{reply:x?}"
            );
        }
    }
    for data in [
        [0x12, 0, 1],
        [0x01, 2, 1],
        [0x01, 1, 4],
        [0x03, 1, 2],
        [0x04, 1, 2],
        [0x06, 1, 2],
        [0x07, 1, 2],
        [0x08, 1, 2],
        [0x17, 1, 2],
    ] {
        let mut wire = Wire::default();
        wire.reply(&[0x26, 0, data[0], data[1], data[2]]);
        wire.reply(&[0x25, 0, 0, 0x40, 7, 0x14, 0]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        assert!(radio.receiver_state(&ReceiverId(SELECTED.into())).is_err());
    }
    for payload in [&[0x1c, 0, 2][..], &[0x1c, 0], &[0x1c, 0, 0, 1]] {
        let mut wire = Wire::default();
        wire.reply(payload);
        assert!(Ic705::new(wire, ADDRESS).unwrap().tx_active().is_err());
    }
}

#[test]
fn duplex_and_invalid_levels_are_not_reported_as_simplex_or_power() {
    for (split, power) in [
        (0x11, [0, 1]),
        (0x12, [0, 1]),
        (2, [0, 1]),
        (0, [2, 0x56]),
        (1, [0, 0x1f]),
    ] {
        let mut wire = Wire::default();
        wire.reply(&[0x26, 0, 1, 0, 1]);
        wire.reply(&[0x25, 0, 0, 0x40, 7, 0x14, 0]);
        wire.reply(&[0x0f, split]);
        wire.reply(&[0x14, 0x0a, power[0], power[1]]);
        wire.reply(&[0x1c, 0, 0]);
        wire.reply(&[3, 0, 0x40, 7, 0x14, 0]);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        let error = radio.state().unwrap_err().to_string();
        if matches!(split, 0x11 | 0x12) {
            assert!(error.contains("duplex"));
            assert_eq!(radio.frequency().unwrap(), 14_074_000);
        } else {
            assert!(error.contains("Reconnect"));
            assert!(radio.frequency().is_err());
        }
    }
}

#[test]
fn idle_collision_or_disconnect_cannot_feed_a_stale_reply_to_a_new_command() {
    for (bytes, reason) in [
        (vec![0xfc], "collision"),
        (vec![0xfe, 0xfe, 0xe0], "peer closed"),
    ] {
        let mut wire = Wire::default();
        wire.input.extend(bytes);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        assert!(
            radio
                .poll_broadcast(deadline)
                .unwrap_err()
                .to_string()
                .contains(reason)
        );
        radio.bus.transport.reply(&[0x03, 0, 0x40, 7, 0x14, 0]);
        assert!(radio.frequency().is_err(), "{reason}");
        assert!(radio.bus.transport.requests.is_empty(), "{reason}");
        assert!(radio.poll_broadcast(deadline).is_err(), "{reason}");
    }

    let mut wire = Wire::default();
    wire.reply(&[0x03, 0, 0x40, 7, 7, 0]);
    let mut fresh = Ic705::new(wire, ADDRESS).unwrap();
    assert!(fresh.poll_broadcast(Instant::now()).unwrap().is_none());
    assert_eq!(fresh.frequency().unwrap(), 7_074_000);
}

#[test]
fn collision_and_disconnect_require_a_fresh_bus() {
    for (input, reason) in [
        (vec![0xfe, 0xfe, 0xfc], "collision"),
        (vec![0xfe, 0xfe, 0xe0], "peer closed"),
    ] {
        let mut wire = Wire::default();
        wire.input.extend(input);
        let mut radio = Ic705::new(wire, ADDRESS).unwrap();
        assert!(radio.frequency().unwrap_err().to_string().contains(reason));
        radio.bus.transport.reply(&[0x03, 0, 0x40, 7, 0x14, 0]);
        assert!(radio.frequency().is_err());
        assert_eq!(radio.bus.transport.requests.len(), 1);
    }
}

#[test]
fn timeout_cannot_match_a_late_reply_to_a_second_read() {
    use crate::radio::icom::TcpTransport;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let stream =
        TcpTransport::connect(listener.local_addr().unwrap(), Duration::from_secs(2)).unwrap();
    let (mut peer, _) = listener.accept().unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let mut radio = Ic705::new(stream, ADDRESS).unwrap();
    assert!(
        radio
            .frequency()
            .unwrap_err()
            .to_string()
            .contains("timeout")
    );
    let mut request = [0; 6];
    peer.read_exact(&mut request).unwrap();
    assert_eq!(request, [0xfe, 0xfe, 0xa4, 0xe0, 3, 0xfd]);
    peer.write_all(&[0xfe, 0xfe, 0xe0, 0xa4, 3, 0, 0x40, 7, 0x14, 0, 0xfd])
        .unwrap();
    assert!(
        radio
            .frequency()
            .unwrap_err()
            .to_string()
            .contains("resynchronization")
    );
}

#[cfg(unix)]
#[test]
fn serial_port_exchanges_fragmented_frequency_frames() {
    use crate::radio::icom::SerialTransport;
    use serialport::SerialPort;
    use std::io::{Read, Write};
    let (mut master, mut slave) = serialport::TTYPort::pair().unwrap();
    slave.set_exclusive(false).unwrap();
    master.set_timeout(Duration::from_secs(3)).unwrap();
    let serial = SerialTransport::open(&slave.name().unwrap(), 19_200).unwrap();
    let model = civ::MODELS
        .iter()
        .find(|model| model.name == "IC-705")
        .unwrap();
    let mut radio = Ic705::new(serial, model.default_address.unwrap()).unwrap();
    std::thread::scope(|scope| {
        let peer = scope.spawn(|| {
            let mut request = [0; 6];
            master.read_exact(&mut request).unwrap();
            assert_eq!(request, [0xfe, 0xfe, 0xa4, 0xe0, 3, 0xfd]);
            master.write_all(&request).unwrap();
            master.write_all(&[0xfe, 0xfe, 0xe0, 0xa4, 3]).unwrap();
            master
                .write_all(&[0x00, 0x40, 0x07, 0x14, 0, 0xfd])
                .unwrap();
        });
        assert_eq!(radio.frequency().unwrap(), 14_074_000);
        peer.join().unwrap();
    });
}
