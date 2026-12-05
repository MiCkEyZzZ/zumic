//! Compact log formatter.
//!
//! Intended for containers with limited space: minimal metadata per record.

use tracing_subscriber::{fmt, layer::Layer as LayerTrait, registry::LookupSpan};

use crate::logging::config::LoggingConfig;

/// Builds a compact formatter layer for space-constrained containers.
pub fn build_compact_layer<S, W>(
    config: &LoggingConfig,
    writer: W,
    with_ansi: bool,
) -> Box<dyn LayerTrait<S> + Send + Sync>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    W: for<'writer> tracing_subscriber::fmt::MakeWriter<'writer> + Send + Sync + 'static,
{
    let compact_fmt = fmt::format().compact();

    let layer = fmt::layer()
        .event_format(compact_fmt)
        .with_writer(writer)
        .with_ansi(with_ansi)
        .with_target(config.console.with_target)
        .with_thread_names(false) // Compact output keeps metadata minimal.
        .with_thread_ids(false)
        .with_line_number(false);

    Box::new(layer)
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::{
        io::{self, Write},
        sync::{Arc, Mutex},
    };

    use tracing::info;
    use tracing_subscriber::{prelude::*, registry::Registry};

    use super::*;

    /// Simple writer wrapper that can be passed to `with_writer`.
    ///
    /// The test verifies that log messages reach the provided writer.
    struct BufferWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for BufferWriter {
        fn write(
            &mut self,
            buf: &[u8],
        ) -> io::Result<usize> {
            let mut guard = self.0.lock().unwrap();
            guard.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Returns a [`MakeWriter`] closure producing a [`BufferWriter`].
    fn make_buffer_writer(
        buf: Arc<Mutex<Vec<u8>>>
    ) -> impl for<'a> tracing_subscriber::fmt::MakeWriter<'a> + Send + Sync + 'static {
        move || BufferWriter(buf.clone())
    }

    #[test]
    fn test_build_compact_layer_smoke_and_output() {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let cfg = LoggingConfig::default();

        // Build a layer with our writer; disable ANSI for determinism.
        let layer = build_compact_layer(&cfg, make_buffer_writer(buf.clone()), false);

        // Register and emit a log record.
        let subscriber = Registry::default().with(layer);
        tracing::subscriber::with_default(subscriber, || {
            info!("compact-test-message");
        });

        // Verify that our message reached the buffer.
        let content = String::from_utf8(buf.lock().unwrap().clone()).unwrap_or_default();
        assert!(
            content.contains("compact-test-message"),
            "expected message in output; got: {content}",
        );
    }

    #[test]
    fn test_build_compact_layer_with_ansi_smoke() {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let cfg = LoggingConfig::default();
        // Compact output is minimal; also check with ANSI enabled.
        let layer = build_compact_layer(&cfg, make_buffer_writer(buf.clone()), true);

        let subscriber = Registry::default().with(layer);
        tracing::subscriber::with_default(subscriber, || {
            info!("compact-ansi-test");
        });

        // It is enough that the writer received data.
        let content = String::from_utf8(buf.lock().unwrap().clone()).unwrap_or_default();
        assert!(
            !content.is_empty(),
            "expected some output when ANSI enabled"
        );
    }
}
