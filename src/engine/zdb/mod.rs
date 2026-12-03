//! ZDB binary format and serialization helpers.
//!
//! This module contains the codec pieces used to persist Zumic data: value
//! encoding and decoding, variable-length integer handling, compression,
//! stream-oriented readers and writers, tags, and file helpers.
//!
//! Higher-level persistence code builds on these primitives to write snapshots
//! and restore them back into the engine.

pub mod compression;
pub mod decode;
pub mod encode;
pub mod file;
pub mod streaming;
pub mod tags;
pub mod varint;

pub use compression::*;
pub use decode::*;
pub use encode::*;
pub use file::*;
pub use streaming::*;
pub use tags::*;
pub use varint::*;
