use super::*;
use crate::{
    radio::{
        interfaces::{PttControl, TxAudioSink},
        registry,
    },
    source::{IqSource, ReadOutcome},
};
use std::net::TcpListener;

type Peer = WebSocket<TcpStream>;
fn server(run: impl FnOnce(Peer) + Send + 'static) -> (Settings, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let settings = Settings {
        endpoint: listener.local_addr().unwrap(),
        receiver: 1,
        stream: Stream::Iq,
    };
    let worker = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
        tcp.set_nodelay(true).unwrap();
        run(tungstenite::accept(tcp).unwrap());
    });
    (settings, worker)
}
fn expect(ws: &mut Peer, cmd: &str) {
    assert_eq!(ws.read().unwrap().into_text().unwrap(), cmd)
}
fn text(ws: &mut Peer, s: &str) {
    ws.send(Message::text(s.to_owned())).unwrap()
}
fn init(ws: &mut Peer) {
    text(
        ws,
        "protocol:ExpertSDR3,2.1;device:SunSDR2DX;trx_count:2;receive_only:false;",
    );
    text(
        ws,
        "DDS:1,14070000;VFO:1,0,14074000;VFO:1,1,7100000;MODULATION:1,DIGU;VFO:0,0,5000000;SPLIT_ENABLE:1,false;XIT_ENABLE:1,false;TX_ENABLE:1,true;TRX:1,false;READY;",
    );
}
fn packet(kind: u32, channels: u32, rate: u32, count: u32, samples: &[f32]) -> Vec<u8> {
    let mut bytes = vec![0; 64];
    for (offset, value) in [
        (0, 1),
        (4, rate),
        (8, 3),
        (20, samples.len() as u32),
        (24, kind),
        (28, channels),
        (32, count),
    ] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes())
    }
    for sample in samples {
        bytes.extend(sample.to_le_bytes())
    }
    bytes
}

#[test]
fn registry_iq_uses_dds_filters_receiver_and_stops() {
    let (settings, worker) = server(|mut ws| {
        init(&mut ws);
        expect(&mut ws, "IQ_SAMPLERATE:96000;");
        expect(&mut ws, "IQ_START:1;");
        let mut frame = packet(0, 2, 96000, 4, &[0.25, -0.5, 0.75, 0.]);
        frame[0] = 0;
        ws.send(Message::binary(frame.clone())).unwrap();
        frame[0] = 1;
        ws.send(Message::binary(frame)).unwrap();
        text(&mut ws, "VFO:1,0,14075000;DDS:1,7074000;");
        ws.send(Message::binary(packet(0, 2, 96000, 5, &[0., 1.])))
            .unwrap();
        expect(&mut ws, "IQ_STOP:1;");
    });
    let cancel = Cancel::new();
    let mut input = registry::open(settings.source(96000, 12345), &cancel).unwrap();
    assert_eq!(input.info().rf_center_hz, 14070000);
    let block = input.read_block(&cancel).unwrap().unwrap();
    assert_eq!(block.samples.len(), 2);
    assert_eq!((block.samples[0].re, block.samples[0].im), (0.25, -0.5));
    assert!(matches!(
        input.read_next(&cancel).unwrap(),
        ReadOutcome::Gap { .. }
    ));
    assert_eq!(
        input.poll_dial().unwrap().unwrap().info.rf_center_hz,
        7074000
    );
    assert_eq!(input.read_block(&cancel).unwrap().unwrap().first_index, 0);
    drop(input);
    worker.join().unwrap();
}
fn audio_start(ws: &mut Peer) {
    for cmd in [
        "AUDIO_SAMPLERATE:12000;",
        "AUDIO_STREAM_CHANNELS:1;",
        "AUDIO_STREAM_SAMPLE_TYPE:float32;",
        "AUDIO_START:1;",
    ] {
        expect(ws, cmd)
    }
}
#[test]
fn audio_uses_the_first_received_frame_after_start_and_resume() {
    use time::OffsetDateTime;

    let (send, ready) = std::sync::mpsc::channel();
    let (mut settings, worker) = server(move |mut ws| {
        init(&mut ws);
        audio_start(&mut ws);
        for _ in 0..2 {
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            for count in 0..2 {
                ws.send(Message::binary(packet(1, 1, 12000, count, &[0.25, 0.5])))
                    .unwrap();
            }
            text(&mut ws, "TRX:1,true;");
            text(&mut ws, "TRX:1,false;");
        }
        expect(&mut ws, "AUDIO_STOP:1;");
    });
    settings.stream = Stream::Audio;
    let cancel = Cancel::new();
    let mut input = Input::open(&settings.source(12000, 12345), &cancel).unwrap();
    for _ in 0..2 {
        let before = OffsetDateTime::now_utc();
        send.send(()).unwrap();
        assert_eq!(input.read_block(&cancel).unwrap().unwrap().first_index, 0);
        let start = input.info().start_utc;
        assert!(start >= before);
        assert_eq!(input.read_block(&cancel).unwrap().unwrap().first_index, 2);
        assert_eq!(input.info().start_utc, start);
        for _ in 0..2 {
            assert!(matches!(
                input.read_next(&cancel).unwrap(),
                ReadOutcome::Gap { .. }
            ));
        }
    }
    drop(input);
    worker.join().unwrap();
}

#[test]
fn audio_tracks_vfo_sideband_and_rejects_counter_gap() {
    let (mut settings, worker) = server(|mut ws| {
        init(&mut ws);
        audio_start(&mut ws);
        text(&mut ws, "modulation:1,digl;vfo:1,0,7040000;");
        for n in [7, 9] {
            ws.send(Message::binary(packet(1, 1, 12000, n, &[-0.25, 0.5])))
                .unwrap();
        }
        expect(&mut ws, "AUDIO_STOP:1;");
    });
    settings.stream = Stream::Audio;
    let cancel = Cancel::new();
    let mut input = Input::open(&settings.source(12000, 12345), &cancel).unwrap();
    assert!(input.is_audio());
    assert_eq!(input.info().rf_center_hz, 14074000);
    assert!(matches!(
        input.read_next(&cancel).unwrap(),
        ReadOutcome::Gap { .. }
    ));
    assert!(input.lower_sideband());
    assert_eq!(
        input.poll_dial().unwrap().unwrap().info.rf_center_hz,
        7040000
    );
    let block = input.read_block(&cancel).unwrap().unwrap();
    assert_eq!(block.samples[1].re, 0.5);
    assert!(
        input
            .read_block(&cancel)
            .unwrap_err()
            .to_string()
            .contains("packet lost")
    );
    drop(input);
    worker.join().unwrap();
}
#[test]
fn cat_rechecks_ptt_before_each_change() {
    let (settings, worker) = server(|mut ws| {
        init(&mut ws);
        expect(&mut ws, "TRX:1;");
        text(&mut ws, "TRX:1,false;");
        expect(&mut ws, "VFO:1,0,7074000;");
        expect(&mut ws, "VFO:1,0;");
        text(&mut ws, "VFO:1,0,7074000;");
        for _ in 0..3 {
            expect(&mut ws, "TRX:1;");
            text(&mut ws, "TRX:0,false;TRX:1,true;");
        }
        assert!(matches!(ws.read(), Ok(Message::Close(_))));
    });
    let mut cat = Client::connect(settings, &Cancel::new()).unwrap();
    cat.set_frequency(7074000).unwrap();
    for error in [
        cat.set_mode("USB").unwrap_err(),
        cat.set_frequency(14074000).unwrap_err(),
        cat.set_split(true).unwrap_err(),
    ] {
        assert!(error.to_string().contains("PTT"), "{error}");
    }
    drop(cat);
    worker.join().unwrap();
}

#[test]
fn cancelled_cat_check_cannot_proceed_to_a_write() {
    let cancel = Cancel::new();
    let stop = cancel.clone();
    let (settings, worker) = server(move |mut ws| {
        init(&mut ws);
        expect(&mut ws, "TRX:1;");
        stop.cancel();
        assert!(matches!(ws.read(), Ok(Message::Close(_))));
    });
    let mut cat = Client::connect(settings, &cancel).unwrap();
    assert!(
        cat.set_frequency(7074000)
            .unwrap_err()
            .is::<crate::Cancelled>()
    );
    drop(cat);
    worker.join().unwrap();
}

#[test]
fn cat_changes_and_reads_back_only_selected_receiver() {
    let (settings, worker) = server(|mut ws| {
        init(&mut ws);
        expect(&mut ws, "TRX:1;");
        text(&mut ws, "TRX:1,false;");
        expect(&mut ws, "VFO:1,0,7074000;");
        expect(&mut ws, "VFO:1,0;");
        text(&mut ws, "VFO:1,0,7074000;");
        expect(&mut ws, "TRX:1;");
        text(&mut ws, "TRX:1,false;");
        expect(&mut ws, "MODULATION:1,LSB;");
        expect(&mut ws, "MODULATION:1;");
        text(&mut ws, "MODULATION:1,LSB;");
        for cmd in ["VFO:1,0;", "MODULATION:1;", "SPLIT_ENABLE:1;", "TRX:1;"] {
            expect(&mut ws, cmd)
        }
        text(
            &mut ws,
            "VFO:1,0,7074000;MODULATION:1,LSB;SPLIT_ENABLE:1,true;TRX:1,false;",
        );
    });
    let mut cat = Client::connect(settings, &Cancel::new()).unwrap();
    assert_eq!(cat.snapshot().device.as_deref(), Some("SunSDR2DX"));
    assert_eq!(cat.snapshot().protocol.as_deref(), Some("ExpertSDR3,2.1"));
    assert!(cat.set_mode("USB;TRX:1,true").is_err());
    cat.set_frequency(7074000).unwrap();
    cat.set_mode("lsb").unwrap();
    let rig = cat.state().unwrap();
    assert_eq!(rig.frequency_hz, 7074000);
    assert_eq!(rig.mode, "LSB");
    assert!(rig.split);
    assert_eq!(rig.ptt, Some(false));
    worker.join().unwrap()
}

#[test]
fn malformed_header_and_nonfinite_samples_fail() {
    use stream::Frame;
    let valid = packet(0, 2, 48000, 1, &[0., 1.]);
    for len in [0, 63, 64, 71] {
        assert!(Frame::parse(&valid[..len]).is_err())
    }
    for (offset, byte) in [(8, 5), (12, 1), (20, 3), (28, 0), (28, 4)] {
        let mut bad = valid.clone();
        bad[offset] = byte;
        assert!(Frame::parse(&bad).is_err())
    }
    assert!(
        Frame::parse(&packet(0, 2, 48000, 1, &[f32::NAN, 0.]))
            .unwrap()
            .samples()
            .is_err()
    );
}
#[test]
fn signed_pcm_widths_decode_little_endian() {
    for (format, width) in [(0, 2), (1, 3), (2, 4)] {
        let mut data = packet(1, 1, 12000, 0, &[0., 0.]);
        data[8] = format;
        data.truncate(64 + 2 * width);
        data[63 + width] = 0x80;
        data[63 + 2 * width] = 0x40;
        let s = stream::Frame::parse(&data).unwrap().samples().unwrap();
        assert_eq!((s[0].re, s[1].re), (-1., 0.5));
    }
}

fn tx_setup(ws: &mut Peer) {
    init(ws);
    audio_start(ws);
    for cmd in [
        "TX_STREAM_AUDIO_BUFFERING:50;",
        "SPLIT_ENABLE:1;",
        "XIT_ENABLE:1;",
        "TX_ENABLE:1;",
        "TRX:1;",
        "MODULATION:1;",
        "VFO:1,0;",
    ] {
        expect(ws, cmd)
    }
    text(
        ws,
        "SPLIT_ENABLE:1,false;XIT_ENABLE:1,false;TRX:1,false;MODULATION:1,DIGU;VFO:1,0,14074000;",
    );
    ws.send(Message::binary(packet(1, 1, 12000, 0, &[0.; 128])))
        .unwrap();
}
#[test]
fn chrono_clocks_padded_audio_and_release_invalidates_permit() {
    let (settings, worker) = server(|mut ws| {
        tx_setup(&mut ws);
        expect(&mut ws, "TRX:1,true,tci;");
        text(&mut ws, "TRX:1,true;");
        expect(&mut ws, "TRX:1;");
        text(&mut ws, "TRX:1,true;");
        for count in [11, 12] {
            let mut clock = packet(3, 1, 12000, count, &[0.; 128]);
            clock.truncate(64);
            ws.send(Message::binary(clock)).unwrap();
            let reply = ws.read().unwrap().into_data();
            assert_eq!(reply.len(), 576);
            assert_eq!(&reply[24..28], &2u32.to_le_bytes());
            assert_eq!(&reply[32..36], &count.to_le_bytes());
            assert_eq!(&reply[64..68], &0.375f32.to_le_bytes());
            if count == 12 {
                assert!(reply[68..].iter().all(|b| *b == 0))
            }
        }
        expect(&mut ws, "TRX:1,false;");
        expect(&mut ws, "TRX:1;");
        text(&mut ws, "TRX:1,false;");
        expect(&mut ws, "AUDIO_STOP:1;");
    });
    let tx = Transmitter::new(settings, 14074000).unwrap();
    let end = Instant::now() + TIMEOUT;
    let permit = tx.prepare_key().unwrap();
    tx.key(permit, end).unwrap();
    let mut sink = tx.output();
    let cancel = Cancel::new();
    sink.write_audio(&[0.375; 129], &cancel, end).unwrap();
    sink.finish(&cancel, end).unwrap();
    tx.release(end).unwrap();
    tx.release(end).unwrap();
    assert!(tx.key(permit, end).is_err());
    assert!(sink.write_audio(&[0.], &cancel, end).is_err());
    worker.join().unwrap()
}
#[test]
fn capture_loss_during_preflight_never_keys() {
    let cancel = Cancel::new();
    let loss = cancel.clone();
    let (settings, worker) = server(move |mut ws| {
        loss.cancel();
        tx_setup(&mut ws);
        expect(&mut ws, "AUDIO_STOP:1;");
    });
    let tx = Transmitter::new(settings, 14074000).unwrap();
    let result = tx.key_with_cancel(tx.prepare_key().unwrap(), Instant::now() + TIMEOUT, &cancel);
    assert!(result.is_err());
    worker.join().unwrap();
}
#[test]
fn wrong_dial_never_keys() {
    let (settings, worker) = server(|mut ws| {
        tx_setup(&mut ws);
        expect(&mut ws, "AUDIO_STOP:1;");
    });
    let tx = Transmitter::new(settings, 7074000).unwrap();
    assert!(
        tx.key(tx.prepare_key().unwrap(), Instant::now() + TIMEOUT)
            .is_err()
    );
    worker.join().unwrap()
}
#[test]
fn missing_ready_times_out() {
    let (settings, worker) = server(|mut ws| {
        text(&mut ws, "PROTOCOL:Thetis,1.9;");
        let _ = ws.read();
    });
    assert!(
        Client::dial(
            settings,
            &Cancel::new(),
            Instant::now() + Duration::from_millis(300)
        )
        .is_err()
    );
    worker.join().unwrap();
}

#[test]
fn operator_stop_ends_iq_and_audio_reads() {
    for (stream, rate, stop_command) in [
        (Stream::Iq, 48000, "IQ_STOP:1;"),
        (Stream::Audio, 12000, "AUDIO_STOP:1;"),
    ] {
        let cancel = Cancel::new();
        let stop = cancel.clone();
        let (mut settings, worker) = server(move |mut ws| {
            init(&mut ws);
            match stream {
                Stream::Iq => {
                    expect(&mut ws, "IQ_SAMPLERATE:48000;");
                    expect(&mut ws, "IQ_START:1;");
                }
                Stream::Audio => audio_start(&mut ws),
            }
            stop.cancel();
            expect(&mut ws, stop_command);
        });
        settings.stream = stream;
        let mut input = Input::open(&settings.source(rate, 1), &cancel).unwrap();
        assert!(matches!(
            input.read_next(&cancel).unwrap(),
            ReadOutcome::End
        ));
        assert!(input.read_block(&cancel).unwrap().is_none());
        drop(input);
        worker.join().unwrap();
    }
}

#[test]
fn disconnect_and_invalid_receiver_fail() {
    for msg in ["TRX_COUNT:1;READY;", "DEVICE:MB1;", "READY"] {
        let (settings, worker) = server(move |mut ws| text(&mut ws, msg));
        assert!(Client::connect(settings, &Cancel::new()).is_err());
        worker.join().unwrap()
    }
}

#[test]
fn missing_key_confirmation_still_requires_physical_release() {
    let (settings, worker) = server(|mut ws| {
        tx_setup(&mut ws);
        expect(&mut ws, "TRX:1,true,tci;");
        text(&mut ws, "TX_ENABLE:1,false;");
        expect(&mut ws, "TRX:1,false;");
        expect(&mut ws, "TRX:1;");
        text(&mut ws, "TRX:1,false;");
        expect(&mut ws, "AUDIO_STOP:1;");
    });
    let tx = Transmitter::new(settings, 14074000).unwrap();
    let end = Instant::now() + TIMEOUT;
    assert!(tx.key(tx.prepare_key().unwrap(), end).is_err());
    tx.release(end).unwrap();
    worker.join().unwrap();
}

#[test]
fn stop_interrupts_stalled_chrono_and_unconfirmed_release_fails() {
    let (started, waiting) = std::sync::mpsc::channel();
    let (settings, worker) = server(move |mut ws| {
        tx_setup(&mut ws);
        expect(&mut ws, "TRX:1,true,tci;");
        text(&mut ws, "TRX:1,true;");
        expect(&mut ws, "TRX:1;");
        started.send(()).unwrap();
        expect(&mut ws, "TRX:1,false;");
        expect(&mut ws, "TRX:1;");
        ws.close(None).unwrap();
    });
    let tx = Transmitter::new(settings, 14074000).unwrap();
    let end = Instant::now() + TIMEOUT;
    tx.key(tx.prepare_key().unwrap(), end).unwrap();
    let mut sink = tx.output();
    let stop = sink.stop_handle();
    let writer = thread::spawn(move || sink.write_audio(&[0.5], &Cancel::new(), end));
    waiting.recv_timeout(TIMEOUT).unwrap();
    assert!(stop.stop(end).is_err());
    assert!(writer.join().unwrap().is_err());
    assert!(tx.prepare_key().is_err());
    worker.join().unwrap();
}

#[test]
fn example_profile_is_receive_only_and_routes_to_tci() {
    let settings =
        crate::settings::Settings::parse(include_str!("../../../../../examples/tci.yaml")).unwrap();
    assert!(!settings.transmit.enabled);
    assert_eq!(
        settings.transmit.ptt,
        Some(crate::settings::TransmitPtt::Tci)
    );
    let config = settings.runtime().unwrap();
    crate::config::validate(&config, true).unwrap();
    assert_eq!(
        Settings::from_source(&config.source).unwrap().stream,
        Stream::Iq
    );
    let manifest = registry::driver_manifest("tci").unwrap();
    assert!(
        manifest.enabled
            && manifest.generic_settings
            && manifest.rx_audio
            && manifest.rx_iq
            && manifest.cat
            && manifest.tx_audio
            && !manifest.tx_iq
    );
}
