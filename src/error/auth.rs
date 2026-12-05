//! Authentication, authorization, and configuration errors.

use thiserror::Error;

/// Access-control list errors.
#[derive(Debug, Error)]
pub enum AclError {
    /// The user already exists.
    #[error("User already exists")]
    UserExists,

    /// The user does not exist.
    #[error("User not found")]
    UserNotFound,

    /// Permission denied.
    #[error("Permission denied")]
    PermissionDenied,

    /// Authentication failed.
    #[error("Authentication failed")]
    AuthFailed,

    /// Invalid ACL rule.
    #[error("Invalid ACL rule")]
    InvalidAclRule(String),

    /// Access to the channel is denied.
    #[error("Channel access denied")]
    ChannelDenied,

    /// Password hashing failed.
    #[error("Password hashing failed")]
    HashingFailed,

    /// Internal serialization failure.
    #[error("Serialize failed")]
    Internal(String),
}

/// Authentication errors.
#[derive(Debug, Error)]
pub enum AuthError {
    /// Authentication failed.
    #[error("Authentication failed")]
    AuthenticationFailed,

    /// The user does not exist.
    #[error("User not found")]
    UserNotFound,

    /// Password processing error.
    #[error("Password error: {0}")]
    Password(#[from] PasswordError),

    /// ACL processing error.
    #[error("ACL error: {0}")]
    Acl(#[from] AclError),

    /// The user already exists.
    #[error("User already exists")]
    UserAlreadyExists,

    /// Too many authentication attempts.
    #[error("Too many tries")]
    TooManyAttempts,
}

/// Password hashing and verification errors.
#[derive(Debug, Error)]
pub enum PasswordError {
    /// Password hashing failed.
    #[error("Password hashing failed")]
    Hash,

    /// Password verification failed.
    #[error("Password verification failed")]
    Verify,
}

/// Configuration loading errors.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// I/O error while reading the configuration file.
    #[error("Config file error: {0}")]
    Io(#[from] std::io::Error),

    /// Configuration parsing error.
    #[error("Parse error: {0}")]
    Parse(String),
}
