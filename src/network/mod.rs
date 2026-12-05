//! Networking subsystem.
//!
//! Contains the server implementation and the ZSP protocol.
//!
//! ## Submodules
//!
//! - `banner`: startup banner printed to the console.
//! - `server`: accepts and processes incoming connections.
//! - `connection`: connection management and helpers for TCP clients/servers.
//! - `connection_state`: connection states and related enums.
//! - `zsp`: the ZSP protocol implementation: framing, parsing, serialization.
//!
//! Importing `network` gives access to the full networking stack.

pub mod admin_commands;
pub mod banner;
pub mod connection;
pub mod connection_registry;
pub mod connection_state;
pub mod server;
pub mod zsp;

pub use zsp::*;
