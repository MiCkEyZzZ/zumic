//! Log sinks.
//!
//! Provides console, file, network (placeholder), rotation, and syslog
//! (placeholder) outputs.

pub mod console;
pub mod file;
pub mod network;
pub mod rotation;
pub mod syslog;

pub use rotation::*;
