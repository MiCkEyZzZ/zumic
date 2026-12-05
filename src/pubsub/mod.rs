//! Publish-subscribe (pub/sub) subsystem.
//!
//! Provides lightweight in-process message broadcasting and subscription
//! management:
//!
//! - `broker`: topic registration, subscriptions, and message delivery.
//! - `intern` (private): channel-name interning shared by subscribers.
//! - `message`: message payloads and metadata for published events.
//! - `subscriber`: subscription logic and stream-like interfaces.
//! - `zsp_integration`: ZSP protocol integration for pub/sub.
//!
//! The public API re-exports `broker`, `message`, `subscriber`, and
//! `zsp_integration`.

pub mod broker;
mod intern;
pub mod message;
pub mod subscriber;
pub mod zsp_integration;

pub use broker::*;
pub(crate) use intern::intern_channel;
pub use message::*;
pub use subscriber::*;
pub use zsp_integration::*;
