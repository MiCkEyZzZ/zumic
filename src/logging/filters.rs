//! Log filter construction.
//!
//! Builds [`EnvFilter`] instances from `RUST_LOG` or [`LoggingConfig`].

use tracing_subscriber::EnvFilter;

use crate::logging::config::LoggingConfig;

/// Builds an [`EnvFilter`] from `RUST_LOG`, falling back to `info`.
#[allow(dead_code)]
pub fn build_filter() -> EnvFilter {
    EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new("info"))
        .unwrap()
}

/// Builds an [`EnvFilter`] from env or the supplied configuration.
#[allow(dead_code)]
pub fn build_filter_from_config(config: &LoggingConfig) -> EnvFilter {
    // Directive derived from the configuration, e.g. "zumic=info,...".
    let directive = config.build_filter_directive();

    // Prefer `RUST_LOG` (or another env filter) when present.
    // `try_from_default_env()` returns `Err` when the variable is unset.
    match EnvFilter::try_from_default_env() {
        Ok(env_filter) => env_filter,
        Err(_) => {
            // Otherwise build the filter from the configuration.
            match EnvFilter::try_new(&directive) {
                Ok(filter) => filter,
                Err(e) => {
                    eprintln!("Invalid log filter directive from config ('{directive}'): {e}; falling back to 'info'");
                    EnvFilter::new("info")
                }
            }
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::{
        env,
        sync::{Arc, Mutex},
    };

    use tracing_subscriber::{fmt, prelude::*, registry::Registry};

    use super::*;

    // Minimal buffered writer for tests.
    struct VecMakeWriter(Arc<Mutex<Vec<u8>>>);

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for VecMakeWriter {
        type Writer = VecWriterGuard;

        fn make_writer(&'a self) -> Self::Writer {
            VecWriterGuard(self.0.clone())
        }
    }

    struct VecWriterGuard(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for VecWriterGuard {
        fn write(
            &mut self,
            buf: &[u8],
        ) -> std::io::Result<usize> {
            let mut locked = self.0.lock().unwrap();
            locked.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn test_build_filter_no_env() {
        env::remove_var("RUST_LOG");

        let _f = build_filter();
        // Success is enough for this smoke test.
    }

    #[test]
    fn test_build_filter_with_env() {
        env::set_var("RUST_LOG", "debug");

        let f = build_filter();

        drop(f);

        env::remove_var("RUST_LOG");
    }

    #[test]
    fn test_envfilter_integration_filters_levels() {
        // Define the mock configuration before executable statements.
        #[derive(Clone)]
        struct FakeCfg(String);

        impl FakeCfg {
            fn build_filter_directive(&self) -> String {
                self.0.clone()
            }
        }

        env::remove_var("RUST_LOG");

        // Mock configuration returning the "warn" directive.
        let cfg = FakeCfg("warn".to_string());
        let directive = cfg.build_filter_directive();

        // Build the environment filter.
        let filter =
            tracing_subscriber::EnvFilter::try_new(&directive).expect("failed to build env filter");

        // Prepare the buffer and subscriber.
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = VecMakeWriter(buffer.clone());
        let layer = fmt::layer().with_writer(writer).with_filter(filter);
        let subscriber = Registry::default().with(layer);

        // Install a temporary default subscriber for the test.
        let _guard = tracing::subscriber::set_default(subscriber);

        // Emit info and warn events.
        tracing::info!("this is an info message that should be filtered out");
        tracing::warn!("this is a warn message that should pass through");

        std::thread::sleep(std::time::Duration::from_millis(50));

        let out = buffer.lock().unwrap();
        let s = String::from_utf8_lossy(&out);

        assert!(s.contains("warn") || s.contains("WARN") || s.contains("this is a warn message"));
        assert!(!s.contains("this is an info message that should be filtered out"));
    }
}
