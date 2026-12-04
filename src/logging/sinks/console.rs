/// Возвращаем boxed trait-объект — согласованно с
/// [`build_formatter_from_config`].
use tracing_subscriber::layer::Layer as LayerTrait;
use tracing_subscriber::registry::LookupSpan;

use crate::logging::{config::LoggingConfig, formatter};

/// Старая ф-я - базовый console layer.
#[must_use]
pub fn layer<S>() -> impl LayerTrait<S>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    tracing_subscriber::fmt::layer().with_writer(std::io::stdout as fn() -> std::io::Stdout)
}

/// Creates a console layer with the specified configuration.
#[must_use]
pub fn layer_with_config<S>(config: &LoggingConfig) -> Box<dyn LayerTrait<S> + Send + Sync>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    let format = config.console_format();
    let with_ansi = config.console.with_ansi;

    formatter::build_formatter_from_config(config, format, with_ansi)
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use tracing::info;
    use tracing_subscriber::{prelude::*, registry::Registry};

    use super::*;
    use crate::logging::config::ConsoleConfig;

    #[test]
    fn test_layer_registers_and_logs_without_panic() {
        let layer = layer::<Registry>();
        let subscriber = Registry::default().with(layer);

        // Используем with_default чтобы не трогать глобальный subscriber навсегда.
        tracing::subscriber::with_default(subscriber, || {
            // Вызов логирования — не должен паниковать.
            info!("test message from test_layer_registers_and_logs_without_panic");
        });
    }

    #[test]
    fn test_layer_with_config_returns_layer_and_works() {
        let cfg = LoggingConfig {
            console_enabled: true,
            console: ConsoleConfig {
                with_ansi: false,
                ..Default::default()
            },
            ..Default::default()
        };

        let boxed_layer = layer_with_config::<Registry>(&cfg);
        let subscriber = Registry::default().with(boxed_layer);

        tracing::subscriber::with_default(subscriber, || {
            info!("test message from test_layer_with_config_returns_layer_and_works");
        });
    }

    #[test]
    fn test_layer_with_config_various_flags() {
        let mut cfg = LoggingConfig::default();

        for ansi in [true, false] {
            cfg.console.with_ansi = ansi;
            cfg.console_enabled = true;

            let _layer = layer_with_config::<Registry>(&cfg);
        }
    }
}
