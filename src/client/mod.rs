//! Client-side API for communicating with a Zumic server.
//!
//! This module provides asynchronous client functionality for interacting
//! with a Zumic server over TCP using the ZSP protocol.
//!
//! The client API is divided into two layers:
//!
//! - [`connection`] provides low-level TCP connection management, command
//!   serialization, and response decoding through [`ClientConnection`].
//! - [`core`] provides the high-level client interface through [`ZumicClient`],
//!   including authentication, connectivity checks, and key-value operations.
//!
//! Most applications should use [`ZumicClient`] for routine server
//! interactions. [`ClientConnection`] is available for use cases that
//! require direct control over protocol-level communication.
//!
//! The public API of [`core`] and [`connection`] is re-exported at this
//! module level, allowing client types to be accessed directly through
//! `crate::client`.

pub mod connection;
pub mod core;

pub use core::*;

pub use connection::*;
