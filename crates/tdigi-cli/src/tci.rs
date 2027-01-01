use clap::Args;
use std::{
    io::{self, Write},
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tdigi_core::{
    Cancel, Result,
    decoder::Mode,
    radio::{
        interfaces::RigControl,
        tci::{Client, Settings, Stream, Transmitter},
    },
    settings::{TransmitPtt, transmit_band_allowed},
    transmit::{StandardMessage, WaveEncoder, controller::Controller, schedule_slot},
};
use time::OffsetDateTime;

#[derive(Args)]
pub struct Cat {
    #[arg(long)]
    endpoint: SocketAddr,
    #[arg(long, default_value_t = 0)]
    tci_receiver: u32,
    #[arg(long)]
    frequency: Option<u64>,
    #[arg(long, value_parser = tdigi_core::radio::tci::MODES, ignore_case = true)]
    modulation: Option<String>,
}
impl Cat {
    pub fn run(self) -> Result<()> {
        let mut client = Client::connect(
            Settings {
                endpoint: self.endpoint,
                receiver: self.tci_receiver,
                stream: Stream::Iq,
            },
            &Cancel::new(),
        )?;
        if let Some(hz) = self.frequency {
            client.set_frequency(hz)?;
        }
        if let Some(mode) = self.modulation {
            client.set_mode(&mode)?;
        }
        let rig = client.state()?;
        let state = client.snapshot();
        writeln!(
            io::stdout().lock(),
            "TCI {} {} DDS {} VFO A {} Hz {} split={} PTT={}",
            state.protocol.as_deref().unwrap_or("unknown"),
            state.device.as_deref().unwrap_or("unknown"),
            state
                .dds
                .map_or_else(|| "unknown".into(), |hz| hz.to_string()),
            rig.frequency_hz,
            rig.mode,
            rig.split,
            rig.ptt.unwrap_or_default()
        )?;
        Ok(())
    }
}

#[derive(Args)]
pub struct Send {
    #[command(flatten)]
    periods: crate::periods::Selection,
    /// Your local TDIGI settings with TCI PTT enabled.
    #[arg(long)]
    settings: PathBuf,
    /// Expected VFO A in Hz. The radio must already be tuned.
    #[arg(long)]
    frequency: u64,
    #[arg(long,value_parser=["ft8","ft4"])]
    mode: String,
    #[arg(long)]
    message: String,
    #[arg(long, default_value = "jt9")]
    jt9: PathBuf,
    /// Confirm your licence covers this transmission and arm one message.
    #[arg(long)]
    licensed: bool,
}
impl Send {
    pub fn run(self) -> Result<()> {
        if !self.licensed {
            return Err("Confirm authorization with --licensed.".into());
        }
        let profile = tdigi_core::settings::Settings::load(&self.settings, true)?;
        let tx = &profile.transmit;
        if !tx.enabled
            || tx.ptt != Some(TransmitPtt::Tci)
            || profile.station.call.is_empty()
            || !transmit_band_allowed(
                profile.station.iaru_region,
                self.frequency.try_into()?,
                tx.offset_hz,
            )
        {
            return Err("Check the TCI transmit profile, station call and band.".into());
        }
        let message = StandardMessage::parse(&self.message)?;
        if message.sender() != profile.station.call {
            return Err(
                "The sending callsign must match station.call in the settings file.".into(),
            );
        }
        let mode = if self.mode == "ft8" {
            Mode::Ft8
        } else {
            Mode::Ft4
        };
        let parity = self
            .periods
            .select(mode, self.frequency, &message, tx.parity)?;
        tdigi_core::callsigns::Callsigns::open().remember_message(message.as_str());
        let settings =
            Settings::from_source(profile.source.as_ref().ok_or("Select a TCI source.")?)?;
        let radio = Transmitter::new(settings, self.frequency)?;
        let controller = Arc::new(Controller::new(
            radio.clone(),
            Duration::from_secs(tx.watchdog_seconds.into()),
        )?);
        controller.enable(&profile)?;
        let cancel = Cancel::new();
        let interrupt = cancel.clone();
        let stop = controller.clone();
        ctrlc::set_handler(move || {
            interrupt.cancel();
            if stop.stop().is_err() {
                let _ = writeln!(io::stderr().lock(), "Check PTT on the radio.");
            }
        })?;
        let samples = WaveEncoder::new(&self.jt9)?.encode(
            mode,
            &message,
            tx.offset_hz.into(),
            tx.level,
            &cancel,
        )?;
        let schedule = schedule_slot(mode, parity, OffsetDateTime::now_utc(), Instant::now())?;
        let _ = writeln!(
            io::stderr().lock(),
            "TCI transmission scheduled. Press Ctrl+C to stop."
        );
        let result = controller.transmit(&mut radio.output(), &samples, schedule.audio_start);
        controller.stop()?;
        result
    }
}

#[cfg(test)]
mod tests {
    use crate::output::Console;
    use crate::{Cli, Command, receive, run};
    use clap::Parser;

    #[test]
    fn tci_rejects_mixed_sources_invalid_audio_and_unarmed_send() {
        for (args, expected) in [
            (
                "m1 live --source tci --endpoint 127.0.0.1:50001 --channel mono",
                "USB",
            ),
            (
                "m1 live --source tci --endpoint 127.0.0.1:50001 --tci-stream audio --offset 200",
                "zero offset",
            ),
            (
                "m1 live --source tci --endpoint 127.0.0.1:50001 --rate 12000",
                "TCI",
            ),
            (
                "m1 live --source usb_audio --tci-receiver 1",
                "--source tci",
            ),
            (
                "tci-send --settings missing --frequency 14074000 --message CQ --mode ft8",
                "--licensed",
            ),
        ] {
            let cli = Cli::try_parse_from(std::iter::once("tdigi").chain(args.split_whitespace()))
                .unwrap();
            let console = Console::new().unwrap();
            let error = match cli.command {
                Command::M1 { command } => receive(command, &console),
                _ => run(cli, &console),
            }
            .unwrap_err()
            .to_string();
            assert!(error.contains(expected), "{args}: {error}");
        }
    }
}
