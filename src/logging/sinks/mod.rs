//! Log sinks.

pub mod console;
pub mod file;
pub mod network;
pub mod rotation;
pub mod syslog;

pub use rotation::*;
