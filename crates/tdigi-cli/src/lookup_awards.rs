use super::ModeArg;
use clap::Args;
use std::{
    io::{self, Write},
    path::PathBuf,
};
use tdigi_core::{
    Result, adif, awards::AwardStore, decoder::Mode, dxcc::CountryFile, reporter::valid_call,
    wsjt_udp::logged::wsjtx_mode,
};

#[derive(Args)]
pub(super) struct LookupAwards {
    /// Read a saved desktop award store (awards.json) without changing it
    #[arg(long, value_name = "FILE")]
    store: PathBuf,
    /// Resolve this callsign using the bundled country data
    #[arg(long)]
    call: String,
    /// Select the ADIF band from the dial frequency in hertz
    #[arg(long, value_name = "HZ")]
    dial_hz: u64,
    /// Check this mode across all saved sources
    #[arg(long, value_enum, ignore_case = true)]
    mode: ModeArg,
}

impl ModeArg {
    fn base_mode(self) -> Mode {
        match self {
            Self::Ft8 => Mode::Ft8,
            Self::Ft4 => Mode::Ft4,
            Self::Js8call => Mode::Js8,
            Self::Olivia => Mode::Olivia,
            Self::Rtty => Mode::Rtty,
            Self::Cw => Mode::Cw,
            Self::Psk31 => Mode::Psk31,
        }
    }
}

impl LookupAwards {
    pub(super) fn run(self) -> Result<()> {
        let countries = CountryFile::bundled();
        if self.call.chars().any(char::is_control)
            || !(valid_call(&self.call) || countries.has_exact_call(self.call.trim()))
        {
            return Err("--call must be a valid callsign".into());
        }
        let call = self.call.trim().to_ascii_uppercase();
        let band = adif::band_from_hz(self.dial_hz)
            .ok_or("--dial-hz must fall within a supported ADIF band")?;
        let mode = wsjtx_mode(self.mode.base_mode());
        let code = countries
            .lookup(&call)
            .and_then(|entity| entity.dxcc_code)
            .ok_or("--call has no DXCC code in the bundled country data")?;

        let store =
            AwardStore::load_for_lookup(&self.store).map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => "--store file was not found",
                io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => {
                    "--store does not contain a valid TDIGI award store"
                }
                _ => "--store must be a readable regular file",
            })?;
        if !store.is_initialized() {
            return Err("--store has no saved award sources".into());
        }
        let status = store.status(code, band, mode);
        writeln!(
            io::stdout().lock(),
            "call={call} dxcc_code={code} band={band} mode={mode} \
             entity_worked={} entity_confirmed={} band_worked={} band_confirmed={} \
             mode_worked={} mode_confirmed={} band_mode_worked={} band_mode_confirmed={}",
            status.entity_worked,
            status.entity_confirmed,
            status.band_worked,
            status.band_confirmed,
            status.mode_worked,
            status.mode_confirmed,
            status.band_mode_worked,
            status.band_mode_confirmed,
        )?;
        Ok(())
    }
}
