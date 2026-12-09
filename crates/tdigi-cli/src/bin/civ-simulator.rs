//! Local CI-V TCP simulator for driver integration tests.
use std::net::TcpListener;

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:4532".into());
    #[cfg(unix)]
    if address == "--pty" {
        return tdigi_core::radio::ic7760::simulator::serve_pty();
    }
    let listener = TcpListener::bind(&address)?;
    println!("CI-V simulator listening on {}", listener.local_addr()?);
    for connection in listener.incoming() {
        if let Err(error) = tdigi_core::radio::ic7760::simulator::serve_tcp(connection?) {
            eprintln!("CI-V simulator connection: {error}");
        }
    }
    Ok(())
}
