//! Key expiration tracking.
//!
//! Re-exports the [`ExpireMap`] TTL registry used to expire keys.

pub mod expire_base;

pub use expire_base::*;
