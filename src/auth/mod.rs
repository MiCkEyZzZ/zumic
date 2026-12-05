//! Authentication and access control.
//!
//! This module provides the core components for user authentication,
//! credential management, session lifecycle management, and authorization.
//!
//! The implementation is organized into the following submodules:
//!
//! - [`acl`] provides access control logic for evaluating permissions and
//!   enforcing authorization rules.
//! - [`config`] defines configuration structures and defaults for
//!   authentication-related components.
//! - [`manager`] coordinates authentication operations and user access
//!   management.
//! - [`password`] provides password hashing and verification utilities.
//! - [`session`] implements session creation, validation, expiration, and
//!   revocation.
//! - [`tokens`] provides token-related functionality for issuing and validating
//!   authentication tokens.
//!
//! The public APIs of [`acl`], [`config`], [`manager`], [`password`], and
//! [`tokens`] are re-exported at this module level for convenient access.
//! Session submodules remain accessible through [`session`].

pub mod acl;
pub mod config;
pub mod manager;
pub mod password;
pub mod session;
pub mod tokens;

pub use acl::*;
pub use config::*;
pub use manager::*;
pub use password::*;
pub use tokens::*;
