//! Client-side helpers for talking to a Zumic server.
//!
//! The module is split into a low-level TCP/ZSP connection layer and a
//! higher-level async client API. Most users should start with
//! [`ZumicClient`], while [`ClientConnection`] is useful when finer control
//! over command encoding and response decoding is needed.

pub mod connection;
pub mod core;

pub use core::*;

pub use connection::*;
