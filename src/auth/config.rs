//! Server authentication configuration and parsing.
//!
//! Defines server-wide authentication settings and per-user access rules.
//! Supports loading configuration from a file or parsing an in-memory
//! configuration string.
//!
//! Supported directives include global passwords, authentication peppers,
//! user authentication settings, key patterns, and permission rules.

use std::{fs, path::Path};

use crate::ConfigError;

/// Server authentication configuration.
#[derive(Debug, Default)]
pub struct ServerConfig {
    /// Optional global password required to authenticate with the server
    pub requirepass: Option<String>,

    /// Optional pepper used during password authentication
    pub auth_pepper: Option<String>,

    /// Users configured for the server
    pub users: Vec<UserConfig>,
}

/// Authentication and authorization settings for an individual user
#[derive(Debug)]
pub struct UserConfig {
    /// Unique username used to identify the user.
    pub username: String,

    /// Whether the user is allowed to authenticate.
    pub enabled: bool,

    /// Whether the user can authenticate without providing a password.
    pub nopass: bool,

    /// Optional password configured for the user.
    pub password: Option<String>,

    /// Key patterns that define which keys the user can access.
    pub keys: Vec<String>,

    /// Permissions granted to or revoked from the user.
    pub permissions: Vec<String>,
}

impl ServerConfig {
    /// Loads and parses a server configuration from a file.
    ///
    /// # Errors
    ///
    /// - Returns a [`ConfigError`] if the file cannot be read or its contents
    ///   contain an invalid user configuration.
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self, ConfigError> {
        let content = fs::read_to_string(path)?;
        Self::parse(&content)
    }

    /// Parses server authentication settings from a configuration string.
    ///
    /// # Errors
    ///
    /// - Returns a [`ConfigError`] if a user directive has an invalid format or
    ///   contains an unknown option.
    pub fn parse(content: &str) -> Result<Self, ConfigError> {
        let mut config = ServerConfig::default();

        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if let Some(pass) = line.strip_prefix("requirepass ") {
                config.requirepass = Some(pass.trim().to_string());
            } else if let Some(pepper) = line.strip_prefix("auth-pepper ") {
                config.auth_pepper = Some(pepper.trim().to_string());
            } else if let Some(user_line) = line.strip_prefix("user ") {
                let user = Self::parse_user(user_line)?;
                config.users.push(user);
            }
        }

        Ok(config)
    }

    /// Parses an individual user configuration directive.
    fn parse_user(line: &str) -> Result<UserConfig, ConfigError> {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            return Err(ConfigError::Parse("Invalid user format".into()));
        }

        let mut user = UserConfig {
            username: parts[0].to_string(),
            enabled: false,
            nopass: false,
            password: None,
            keys: Vec::new(),
            permissions: Vec::new(),
        };

        for part in &parts[1..] {
            match *part {
                "on" => user.enabled = true,
                "off" => user.enabled = false,
                "nopass" => user.nopass = true,
                _ if part.starts_with('~') => user.keys.push(part.to_string()),
                _ if part.starts_with('>') => {
                    user.password = Some(part[1..].to_string());
                }
                _ if part.starts_with('+') || part.starts_with('-') => {
                    user.permissions.push(part.to_string());
                }
                _ => {
                    return Err(ConfigError::Parse(format!(
                        "Unknown user directive: {part}"
                    )))
                }
            }
        }

        Ok(user)
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_requirepass() {
        let content = "requirepass kinzaza";
        let config = ServerConfig::parse(content).unwrap();

        assert_eq!(config.requirepass.unwrap(), "kinzaza");
        assert_eq!(config.users.len(), 0);
    }

    #[test]
    fn test_parse_single_user() {
        let content = "user default on nopass ~* +@all";
        let config = ServerConfig::parse(content).unwrap();

        assert_eq!(config.users.len(), 1);

        let user = &config.users[0];

        assert_eq!(user.username, "default");
        assert!(user.enabled);
        assert!(user.nopass);
        // Проверяем, что директива ключей присутствует в виде строки "~*"
        assert!(user.keys.contains(&"~*".to_string()));
        // Проверяем, что директива прав присутствует
        assert!(user.permissions.contains(&"+@all".to_string()));
    }

    #[test]
    fn test_parse_multiple_users() {
        let content = "\
    requirepass kinzaza
    user default on nopass ~* +@all
    user anton on >supersecret ~data:* +get +set";
        let config = ServerConfig::parse(content).unwrap();

        assert_eq!(config.requirepass.unwrap(), "kinzaza");
        assert_eq!(config.users.len(), 2);

        let anton = &config.users[1];

        assert_eq!(anton.username, "anton");
        assert!(anton.enabled);
        // Здесь пароль хранится без префикса '>', т.е. просто "supersecret"
        assert_eq!(anton.password.as_ref().unwrap(), "supersecret");
        assert!(anton.keys.contains(&"~data:*".to_string()));
        assert!(anton.permissions.contains(&"+get".to_string()));
        assert!(anton.permissions.contains(&"+set".to_string()));
    }

    #[test]
    fn test_parse_invalid_user_format() {
        // Должно вернуть ошибку, так как формат пользователя неверный (меньше 3-х
        // частей)
        let content = "user default";
        let result = ServerConfig::parse(content);

        assert!(result.is_err());
    }

    #[test]
    fn test_unknown_directive() {
        // Если встретилась неизвестная директива, должен возникнуть ParseError
        let content = "user default on unknown_directive";
        let result = ServerConfig::parse(content);

        assert!(result.is_err());
    }
}
