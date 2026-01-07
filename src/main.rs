//! Icebreaker WiFi Setup Tool
//!
//! Configures WiFi credentials on Icebreaker Scout devices via Bluetooth LE.

mod ble;
mod cli;
mod protocol;

use anyhow::Result;
use tracing::info;

#[tokio::main]
async fn main() -> Result<()> {
    // Initialize logging
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive(tracing::Level::INFO.into()),
        )
        .init();

    info!("Icebreaker WiFi Setup Tool v{}", env!("CARGO_PKG_VERSION"));

    // Run the main workflow
    cli::run().await
}
