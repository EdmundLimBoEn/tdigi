use clap::Args;
use std::{net::SocketAddr, time::Duration};
use tdigi_core::{
    Result, SessionStats,
    settings::WsjtxUdpSettings,
    wsjt_udp::broadcast::{Broadcaster, Config},
};

#[derive(Args)]
pub(super) struct Options {
    /// Send WSJT-X UDP status and FT8/FT4 decodes to this numeric address.
    #[arg(long, value_name = "IP:PORT")]
    wsjtx_udp: Option<SocketAddr>,
    /// Base client ID for WSJT-X UDP output (default TDIGI).
    #[arg(long, requires = "wsjtx_udp")]
    wsjtx_id: Option<String>,
    /// IPv4 multicast time to live (default 1).
    #[arg(long, requires = "wsjtx_udp")]
    wsjtx_ttl: Option<u8>,
}

impl Options {
    pub(super) fn config(&self) -> Result<Option<Config>> {
        let Some(target) = self.wsjtx_udp else {
            return Ok(None);
        };
        let mut settings = WsjtxUdpSettings {
            enabled: true,
            host: target.ip().to_string(),
            port: target.port(),
            ..Default::default()
        };
        if let Some(id) = &self.wsjtx_id {
            settings.client_id.clone_from(id);
        }
        if let Some(ttl) = self.wsjtx_ttl {
            settings.multicast_ttl = ttl;
        }
        settings.normalize_validate()?;
        Ok(Some(Config {
            target,
            client_id: settings.client_id,
            multicast_ttl: settings.multicast_ttl,
            de_call: String::new(),
            de_grid: String::new(),
            tx_df: 0,
        }))
    }
}

pub(super) fn start(config: Option<Config>, live: bool) -> Broadcaster {
    let output = Broadcaster::default();
    if let Some(config) = config {
        output.configure(Some(config));
        output.begin_session(live);
    }
    output
}

pub(super) fn finish(output: Broadcaster, result: Result<SessionStats>) -> Result<SessionStats> {
    // Drain on capture errors too, preserving the original session failure.
    let status = output.finish(Duration::from_secs(2));
    let stats = result?;
    let status = status.map_err(|_| "WSJT-X UDP output did not finish sending.")?;
    if status.errors != 0 || status.dropped != 0 {
        return Err(format!(
            "WSJT-X UDP output lost messages ({} dropped, {} errors). {}",
            status.dropped,
            status.errors,
            status.last_error.as_deref().unwrap_or_default()
        )
        .trim_end()
        .into());
    }
    Ok(stats)
}
