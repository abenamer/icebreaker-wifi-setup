//! Icebreaker WiFi Setup Tool
//!
//! Configures WiFi credentials on Icebreaker Scout devices via Bluetooth LE.

mod ble;
mod cli;
mod config;
mod protocol;

use anyhow::Result;
use tracing::info;

use rust_i18n::i18n;
i18n!("locales");

#[tokio::main]
async fn main() -> Result<()> {
    // Initialize logging.
    // Default: keep logs quiet so they don't pollute the interactive UI.
    // Use `--debug` (or set `RUST_LOG`) to see detailed BLE traces.
    let debug_enabled = std::env::args().any(|a| a == "--debug" || a == "-d");
    let default_level = if debug_enabled {
        tracing_subscriber::filter::LevelFilter::DEBUG
    } else {
        tracing_subscriber::filter::LevelFilter::WARN
    };

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env().add_directive(default_level.into()),
        )
        .init();

    info!("Icebreaker WiFi Setup Tool v{}", env!("CARGO_PKG_VERSION"));

    // Load configuration and set language
    let mut config = config::Config::load()?;

    if config.language.is_none() {
        let language_options = vec!["English", "Español"];
        let page_size = language_options.len();
        let selection =
            inquire::Select::new("Select Language / Seleccionar Idioma", language_options)
                .with_page_size(page_size)
                .prompt()?;

        let locale = match selection {
            "English" => "en",
            "Español" => "es",
            _ => "en",
        };

        config.language = Some(locale.to_string());
        config.save()?;
    }

    if let Some(lang) = &config.language {
        rust_i18n::set_locale(lang);
    }

    // Run the main workflow
    cli::run().await
}
