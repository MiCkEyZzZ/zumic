//! Formatter selection.
//!
//! Dispatches to the compact, JSON, or pretty formatter based on
//! [`LogFormat`].

use std::io::{self, Stdout};

use tracing_subscriber::{layer::Layer as LayerTrait, registry::LookupSpan};

use crate::logging::{
    config::{LogFormat, LoggingConfig},
    formats,
};

/// Builds a formatter layer for console output.
pub fn build_formatter_from_config<S>(
    config: &LoggingConfig,
    format: LogFormat,
    with_ansi: bool,
) -> Box<dyn LayerTrait<S> + Send + Sync>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    let writer: fn() -> Stdout = io::stdout;

    match format {
        LogFormat::Json => formats::json::build_json_layer(config, writer, with_ansi),
        LogFormat::Pretty => formats::pretty::build_pretty_layer(config, writer, with_ansi),
        LogFormat::Compact => formats::compact::build_compact_layer(config, writer, with_ansi),
    }
}

/// Builds a formatter layer for file output using a custom writer.
pub fn build_file_formatter_from_config<S, W>(
    config: &LoggingConfig,
    format: LogFormat,
    writer: W,
) -> Box<dyn LayerTrait<S> + Send + Sync>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    W: for<'writer> tracing_subscriber::fmt::MakeWriter<'writer> + Send + Sync + 'static,
{
    match format {
        LogFormat::Json => formats::json::build_json_layer(config, writer, false),
        LogFormat::Pretty => formats::pretty::build_pretty_layer(config, writer, false),
        LogFormat::Compact => formats::compact::build_compact_layer(config, writer, false),
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use tracing_subscriber::registry::Registry;

    use super::*;
    use crate::logging::config::{LogFormat, LoggingConfig};

    // Compile-time check that the type is Send + Sync.
    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn test_build_formatter_from_config_smoke() {
        // Use the default configuration.
        let cfg = LoggingConfig::default();
        // Use `Registry` as the concrete subscriber.
        let _json = build_formatter_from_config::<Registry>(&cfg, LogFormat::Json, true);
        let _pretty = build_formatter_from_config::<Registry>(&cfg, LogFormat::Pretty, true);
        let _compact = build_formatter_from_config::<Registry>(&cfg, LogFormat::Compact, true);
        // Reaching this point without a panic is enough for the smoke test.
    }

    #[test]
    fn test_layer_is_send_sync() {
        // Type-level check: compilation is enough for this test.
        type LayerBox = Box<dyn tracing_subscriber::layer::Layer<Registry> + Send + Sync>;

        assert_send_sync::<LayerBox>();
    }
}
