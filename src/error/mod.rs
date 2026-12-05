//! Error handling for all parts of the system.
//!
//! Contains the error types and related utilities.

/// Authentication and access-control errors.
pub mod auth;
/// Networking errors.
pub mod network;
/// Parsing errors for incoming data and commands.
pub mod parser;
/// Pub/sub errors.
pub mod pubsub;
/// Slot manager migration and rebalance errors.
pub mod slot_manager;
/// General system errors that do not fit other categories.
pub mod system;
/// ZDB storage format version errors.
pub mod zdb_version;
/// ZSP frame decoding errors.
pub mod zsp_decoder;
/// ZSP frame encoding errors.
pub mod zsp_encoder;
/// ZSP command parsing errors.
pub mod zsp_parser;
/// ZSP serialization errors.
pub mod zsp_serialization;

pub use auth::*;
pub use network::*;
pub use parser::*;
pub use pubsub::*;
pub use slot_manager::*;
pub use system::*;
pub use zdb_version::*;
pub use zsp_decoder::*;
pub use zsp_encoder::*;
pub use zsp_parser::*;
pub use zsp_serialization::*;
