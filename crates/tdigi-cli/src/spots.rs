use super::{Console, DecodeOutput, diagnostic};
use tdigi_core::{
    Result, adif,
    awards::AwardStore,
    cluster::{Event, Message},
    dxcc::CountryFile,
    settings::SettingsFile,
};

#[derive(clap::Args)]
pub(super) struct Spots {
    /// Override the saved cluster (default SARTS, Singapore)
    #[arg(long, value_name = "HOST:PORT")]
    cluster: Option<String>,
    /// Override My Call for this connection
    #[arg(long)]
    call: Option<String>,
    /// Write one JSON object per spot, including DXCC award status
    #[arg(long)]
    json: bool,
    /// Show only this ADIF band, e.g. 20m
    #[arg(long)]
    band: Option<String>,
    /// Show only new entities, bands or modes
    #[arg(long)]
    needed: bool,
}

impl Spots {
    pub fn run(self, console: &Console) -> Result<()> {
        let profile = "org.tdigi.desktop";
        let config = dirs::config_dir()
            .ok_or("Cannot locate desktop settings")?
            .join(profile)
            .join("config.yaml");
        let settings = SettingsFile::load_desktop(&config, None)?.settings;
        let mut cluster = settings.cluster;
        if self.cluster.is_some() {
            cluster.custom = self.cluster;
        }
        let login = cluster.login(self.call.as_deref().unwrap_or(&settings.station.call))?;
        let band = self.band.map(|b| b.to_ascii_lowercase());
        if band.as_deref().is_some_and(|b| !adif::is_standard_band(b)) {
            return Err("Use an ADIF band such as 20m".into());
        }
        let path = dirs::data_dir()
            .ok_or("Cannot locate desktop awards")?
            .join(profile);
        let index = AwardStore::load(&path.join("awards.json"))?.index();
        let countries = CountryFile::saved_or_bundled(&path.join("cty.json"));
        console.install_interrupt_handler()?;
        let mut out = DecodeOutput::new(console);
        login.run(&console.session_cancel(), |event| match event {
            Event::Message(Message::Spot(spot)) => {
                if band.is_some() && band.as_deref() != spot.band {
                    return;
                }
                let report = spot.report(&countries, Some(&index), &settings.station.grid);
                if self.needed && !report.needed {
                    return;
                }
                out.line(if self.json {
                    serde_json::to_string(&report).map_err(std::io::Error::other)
                } else {
                    Ok(format!(
                        "{} {:>10.3} kHz {:<12} {:<6} {:<6} {:<12} {:<20} {:?}  {}",
                        spot.utc,
                        report.frequency_khz,
                        spot.call,
                        spot.band.unwrap_or("—"),
                        spot.mode.unwrap_or("—"),
                        spot.spotter,
                        report.entity.as_deref().unwrap_or("—"),
                        report.credit,
                        spot.comment
                    ))
                });
            }
            Event::Retry(reason) => {
                diagnostic!(console, "DX cluster disconnected ({reason}). Retrying…")
            }
            Event::Online => diagnostic!(console, "DX cluster connected"),
            _ => {}
        });
        out.finish(Ok(()))
    }
}
