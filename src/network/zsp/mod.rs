//! The ZSP (Zumic Serialization Protocol) wire protocol.
//!
//! Contains:
//! - `frame`: low-level frame encoding and decoding.
//! - `protocol`: command parsing and response serialization.
//!
//! Re-exports the core protocol types:
//! - `ZspDecoder`, `ZspEncoder`, `ZspFrame`, and the `MAX_ARRAY_DEPTH`,
//!   `MAX_BULK_LENGTH`, `MAX_LINE_LENGTH` limits.
//! - `Command` and `Response` for representing client commands and server
//!   responses.

pub mod frame;
pub mod protocol;

pub use frame::*;
pub use protocol::*;
