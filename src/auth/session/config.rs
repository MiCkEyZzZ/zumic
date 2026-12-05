//! Configuration for session lifetime, validation, and cleanup.
//!
//! Defines [`SessionConfig`] and its builder, [`SessionConfigBuilder`],
//! which provide configurable session expiration, per-user session limits,
//! client validation, and expired-session cleanup intervals.
//!
//! The builder supports partial configuration: any option not explicitly
//! provided retains its default value.

use std::time::Duration;

/// Configuration options for user sessions.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Maximum amount of time a session remains valid.
    pub ttl: Duration,

    /// Maximum number of concurrent sessions allowed per user.
    pub max_sessions_per_user: Option<usize>,

    /// Whether a session must be used from the IP address associated with it.
    pub validate_ip: bool,

    /// Whether a session must be used with the User-Agent associated with it.
    pub validate_user_agent: bool,

    /// Interval between operations that remove expired sessions.
    pub cleanup_interval: Duration,
}

/// Builder for constructing a [`SessionConfig`].
#[derive(Debug, Default)]
pub struct SessionConfigBuilder {
    ttl: Option<Duration>,
    #[allow(clippy::pedantic)]
    max_session_per_user: Option<Option<usize>>,
    validate_ip: Option<bool>,
    validate_user_agent: Option<bool>,
    cleanup_interval: Option<Duration>,
}

impl SessionConfig {
    /// Creates a builder initialized with no explicit overrides.
    #[must_use]
    pub fn builder() -> SessionConfigBuilder {
        SessionConfigBuilder::default()
    }
}

impl SessionConfigBuilder {
    /// Sets the maximum lifetime of a session.
    #[must_use]
    pub const fn ttl(
        mut self,
        ttl: Duration,
    ) -> Self {
        self.ttl = Some(ttl);
        self
    }

    /// Sets the maximum number of concurrent sessions allowed per user.
    #[must_use]
    pub const fn max_sessions_per_user(
        mut self,
        max: usize,
    ) -> Self {
        self.max_session_per_user = Some(Some(max));
        self
    }

    /// Disables the per-user session limit.
    #[must_use]
    pub const fn unlimited_sessions(mut self) -> Self {
        self.max_session_per_user = Some(None);
        self
    }

    /// Enables or disables IP address validation for sessions.
    #[must_use]
    pub const fn validate_ip(
        mut self,
        validate: bool,
    ) -> Self {
        self.validate_ip = Some(validate);
        self
    }

    /// Enables or disables User-Agent validation for sessions.
    #[must_use]
    pub const fn validate_user_agent(
        mut self,
        validate: bool,
    ) -> Self {
        self.validate_user_agent = Some(validate);
        self
    }

    /// Sets the interval between expired-session cleanup operations.
    #[must_use]
    pub const fn cleanup_interval(
        mut self,
        interval: Duration,
    ) -> Self {
        self.cleanup_interval = Some(interval);
        self
    }

    /// Builds the session configuration.
    #[must_use]
    pub fn build(self) -> SessionConfig {
        let default = SessionConfig::default();
        SessionConfig {
            ttl: self.ttl.unwrap_or(default.ttl),
            max_sessions_per_user: self
                .max_session_per_user
                .unwrap_or(default.max_sessions_per_user),
            validate_ip: self.validate_ip.unwrap_or(default.validate_ip),
            validate_user_agent: self
                .validate_user_agent
                .unwrap_or(default.validate_user_agent),
            cleanup_interval: self.cleanup_interval.unwrap_or(default.cleanup_interval),
        }
    }
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            ttl: Duration::from_hours(1),             // 1ч
            max_sessions_per_user: Some(5),           // максимум 5 сессий
            validate_ip: true,                        // проверяем IP
            validate_user_agent: true,                // проверяем User-Agent
            cleanup_interval: Duration::from_mins(3), // очистка каждые 5 минут
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = SessionConfig::default();

        assert_eq!(config.ttl, Duration::from_hours(1));
        assert_eq!(config.max_sessions_per_user, Some(5));
        assert!(config.validate_ip);
        assert!(config.validate_user_agent);
        assert_eq!(config.cleanup_interval, Duration::from_mins(3));
    }

    #[allow(clippy::duration_suboptimal_units)]
    #[test]
    fn test_builder_full_customization() {
        let config = SessionConfig::builder()
            .ttl(Duration::from_secs(7200))
            .max_sessions_per_user(10)
            .validate_ip(false)
            .validate_user_agent(false)
            .cleanup_interval(Duration::from_secs(600))
            .build();

        assert_eq!(config.ttl, Duration::from_secs(7200));
        assert_eq!(config.max_sessions_per_user, Some(10));
        assert!(!config.validate_ip);
        assert!(!config.validate_user_agent);
        assert_eq!(config.cleanup_interval, Duration::from_secs(600));
    }

    #[allow(clippy::duration_suboptimal_units)]
    #[test]
    fn test_builder_partial() {
        let config = SessionConfig::builder()
            .ttl(Duration::from_secs(1800))
            .validate_user_agent(false)
            .build();

        assert_eq!(config.ttl, Duration::from_secs(1800));
        assert!(!config.validate_user_agent);
        // Остальные параметры из default
        assert_eq!(config.max_sessions_per_user, Some(5));
        assert!(config.validate_ip);
    }

    #[test]
    fn test_builder_unlimited_sessions() {
        let config = SessionConfig::builder().unlimited_sessions().build();

        assert_eq!(config.max_sessions_per_user, None);
    }

    #[test]
    fn test_disable_all_validation() {
        let config = SessionConfig::builder()
            .validate_ip(false)
            .validate_user_agent(false)
            .build();

        assert!(!config.validate_ip);
        assert!(!config.validate_user_agent);
    }
}
