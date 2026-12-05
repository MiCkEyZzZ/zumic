//! JWT-based authentication and token lifecycle management.
//!
//! Provides token generation, signature verification, refresh, revocation,
//! introspection, and automatic cleanup of expired revoked tokens.

use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose, Engine as _};
use dashmap::DashMap;
use hmac::{digest::KeyInit, Hmac};
use jwt::{SignWithKey, VerifyWithKey};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::sync::RwLock;
use uuid::Uuid;
use zumic_error::{AuthError, StackError, ZumicResult};

/// Claims stored in a signed authentication token.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TokenClaims {
    /// Unique token identifier used for revocation tracking
    pub jti: String,

    /// Subject associated with the token, typically a username
    pub sub: String,

    /// Comma-separated permissions granted by the token
    pub permissions: String,

    /// Token issuance timestamp as Unix time in seconds
    pub iat: u64,

    /// Token expiration timestamp as Unix time in seconds
    pub exp: u64,

    /// Token purpose, either `access` or `refresh`
    pub token_type: String,
}

/// Configuration for token generation and lifecycle management.
#[derive(Debug, Clone)]
pub struct TokenConfig {
    /// Lifetime of access tokens in seconds
    pub access_token_ttl: u64,

    /// Lifetime of refresh tokens in seconds
    pub refresh_token_ttl: u64,

    /// Secret key used to sign and verify tokens with HMAC-SHA256
    pub secret_key: String,

    /// Whether automatic cleanup of expired revoked tokens is enabled
    pub auto_cleanup: bool,

    /// Interval between revoked-token cleanup operations in seconds
    pub cleanup_interval: u64,
}

/// Pair of access and refresh tokens returned after authentication.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenPair {
    /// Signed access token
    pub access_token: String,

    /// Signed refresh token
    pub refresh_token: String,

    /// Access token lifetime in seconds
    pub expires_in: u64,
}

/// Manages JWT generation, verification, refresh, and revocation.
#[derive(Clone)]
pub struct TokenManager {
    config: Arc<RwLock<TokenConfig>>,
    revoked_tokens: Arc<DashMap<String, u64>>,
    hmac_key: Arc<RwLock<Hmac<Sha256>>>,
}

impl TokenConfig {
    /// Creates a configuration using the supplied signing secret.
    pub fn with_secret(secret: impl Into<String>) -> Self {
        Self {
            secret_key: secret.into(),
            ..Default::default()
        }
    }

    /// Sets the access token lifetime in seconds.
    #[must_use]
    pub const fn access_ttl(
        mut self,
        ttl: u64,
    ) -> Self {
        self.access_token_ttl = ttl;
        self
    }

    /// Sets the refresh token lifetime in seconds.
    #[must_use]
    pub const fn refresh_ttl(
        mut self,
        ttl: u64,
    ) -> Self {
        self.refresh_token_ttl = ttl;
        self
    }

    /// Generates a random signing secret encoded as Base64.
    fn generate_secret() -> String {
        use rand::Rng;

        let mut rng = rand::thread_rng();
        let bytes: Vec<u8> = (0..32).map(|_| rng.gen()).collect();
        general_purpose::STANDARD.encode(&bytes)
    }
}

impl TokenManager {
    #[allow(clippy::needless_pass_by_value)]
    /// Creates a token manager with the supplied configuration.
    ///
    /// # Errors
    ///
    /// - Returns an error if the HMAC signing key cannot be initialized.
    pub fn new(config: TokenConfig) -> ZumicResult<Self> {
        let key = Hmac::<Sha256>::new_from_slice(config.secret_key.as_bytes()).map_err(|_| {
            AuthError::InvalidKey {
                reason: "asd".to_string(),
            }
        })?;
        let manager = Self {
            config: Arc::new(RwLock::new(config.clone())),
            revoked_tokens: Arc::new(DashMap::new()),
            hmac_key: Arc::new(RwLock::new(key)),
        };

        if config.auto_cleanup {
            let mgr = manager.clone();

            tokio::spawn(async move {
                mgr.cleanup_loop().await;
            });
        }

        Ok(manager)
    }

    /// Generates a new access and refresh token pair for a user.
    ///
    /// # Errors
    ///
    /// - Returns an error if either token cannot be signed.
    pub async fn generate_token_pair(
        &self,
        username: &str,
        permissions: &[&str],
    ) -> ZumicResult<TokenPair> {
        let config = self.config.read().await;
        let now = Self::current_timestamp();
        let access_jti = Uuid::new_v4().to_string();
        let access_claims = TokenClaims {
            jti: access_jti,
            sub: username.to_string(),
            permissions: permissions.join(","),
            iat: now,
            exp: now + config.access_token_ttl,
            token_type: "access".to_string(),
        };
        let refresh_jti = Uuid::new_v4().to_string();
        let refresh_claims = TokenClaims {
            jti: refresh_jti,
            sub: username.to_string(),
            permissions: permissions.join(","),
            iat: now,
            exp: now + config.refresh_token_ttl,
            token_type: "refresh".to_string(),
        };
        let key = self.hmac_key.read().await;
        let access_token =
            access_claims
                .sign_with_key(&*key)
                .map_err(|_| AuthError::SigningFailed {
                    reason: "sdsd".to_string(),
                })?;
        let refresh_token =
            refresh_claims
                .sign_with_key(&*key)
                .map_err(|_| AuthError::SigningFailed {
                    reason: "sdsd".to_string(),
                })?;

        Ok(TokenPair {
            access_token,
            refresh_token,
            expires_in: config.access_token_ttl,
        })
    }

    /// Verifies a token's signature, expiration, and revocation status.
    ///
    /// # Errors
    ///
    /// - Returns an authentication error if the token is invalid, expired, or
    ///   has been revoked.
    pub async fn verify_token(
        &self,
        token: &str,
    ) -> ZumicResult<TokenClaims> {
        let key = self.hmac_key.read().await;
        let claims: TokenClaims =
            token
                .verify_with_key(&*key)
                .map_err(|_| AuthError::InvalidToken {
                    reason: "sd".to_string(),
                })?;

        let now = Self::current_timestamp();
        if claims.exp < now {
            Err(AuthError::InvalidToken {
                reason: "asd".to_string(),
            })?;
        }

        if self.is_revoked(&claims.jti) {
            return Err(StackError::from(AuthError::Revoked {
                reason: "df".to_string(),
            }));
        }

        Ok(claims)
    }

    /// Issues a new token pair using a valid refresh token.
    ///
    /// # Errors
    ///
    /// - Returns an error if the refresh token is invalid, expired, revoked, or
    ///   is not a refresh token, or if the new tokens cannot be signed.
    pub async fn refresh_access_token(
        &self,
        refresh_token: &str,
    ) -> ZumicResult<TokenPair> {
        let claims = self.verify_token(refresh_token).await?;

        if claims.token_type != "refresh" {
            return Err(StackError::from(AuthError::InvalidToken {
                reason: "sd".to_string(),
            }));
        }

        let permissions: Vec<&str> = claims.permissions.split(',').collect();

        self.generate_token_pair(&claims.sub, &permissions).await
    }

    /// Marks a token identifier as revoked until its expiration timestamp.
    pub fn revoke_token(
        &self,
        jti: &str,
        exp: u64,
    ) {
        self.revoked_tokens.insert(jti.to_string(), exp);
    }

    /// Revokes a token after verifying its claims.
    ///
    /// # Errors
    ///
    /// - Returns an error if the token cannot be verified or has already been
    ///   revoked.
    pub async fn revoke_token_claims(
        &self,
        token: &str,
    ) -> ZumicResult<()> {
        let claims = self.verify_token(token).await?;

        self.revoke_token(&claims.jti, claims.exp);

        Ok(())
    }

    /// Checks whether a token identifier has been revoked.
    #[must_use]
    pub fn is_revoked(
        &self,
        jti: &str,
    ) -> bool {
        self.revoked_tokens.contains_key(jti)
    }

    /// Returns the number of currently stored revoked token identifiers.
    #[must_use]
    pub fn revoked_count(&self) -> usize {
        self.revoked_tokens.len()
    }

    /// Returns the verified claims contained in a token.
    ///
    /// # Errors
    ///
    /// - Returns an error if the token is invalid, expired, or revoked.
    pub async fn introspect(
        &self,
        token: &str,
    ) -> ZumicResult<TokenClaims> {
        self.verify_token(token).await
    }

    /// Removes expired entries from the revoked-token registry.
    #[must_use]
    pub fn cleanup_expired(&self) -> usize {
        let now = Self::current_timestamp();
        let mut removed = 0;

        self.revoked_tokens.retain(|_, exp| {
            let keep = *exp > now;
            if !keep {
                removed += 1;
            }
            keep
        });

        removed
    }

    /// Runs periodic cleanup of expired revoked tokens.
    async fn cleanup_loop(&self) {
        let interval = {
            let config = self.config.read().await;

            Duration::from_secs(config.cleanup_interval)
        };

        loop {
            tokio::time::sleep(interval).await;

            let removed = self.cleanup_expired();

            if removed > 0 {
                tracing::debug!("Cleaned up {} expired revoked tokens", removed);
            }
        }
    }

    /// Returns the current Unix timestamp in seconds.
    fn current_timestamp() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }
}

impl Default for TokenConfig {
    fn default() -> Self {
        Self {
            access_token_ttl: 15 * 60,
            refresh_token_ttl: 7 * 24 * 3600,
            secret_key: Self::generate_secret(),
            auto_cleanup: true,
            cleanup_interval: 3600,
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::unused_async)]
    async fn setup_manager() -> TokenManager {
        let config = TokenConfig::default().access_ttl(60).refresh_ttl(3600);
        TokenManager::new(config).unwrap()
    }

    #[tokio::test]
    async fn test_generate_and_verify_token() {
        let manager = setup_manager().await;
        let pair = manager
            .generate_token_pair("cry", &["+@read", "+get"])
            .await
            .unwrap();
        let claims = manager.verify_token(&pair.access_token).await.unwrap();

        assert_eq!(claims.sub, "cry");
        assert_eq!(claims.permissions, "+@read,+get");
        assert_eq!(claims.token_type, "access");

        let refresh_claims = manager.verify_token(&pair.refresh_token).await.unwrap();

        assert_eq!(refresh_claims.sub, "cry");
        assert_eq!(refresh_claims.token_type, "refresh");
    }

    #[tokio::test]
    async fn test_refresh_token_flow() {
        let manager = setup_manager().await;
        let pair = manager
            .generate_token_pair("stepan", &["+@admin"])
            .await
            .unwrap();
        // Используем refresh токен, чтобы получить новый токен доступа
        let new_pair = manager
            .refresh_access_token(&pair.refresh_token)
            .await
            .unwrap();
        // Новый токен доступа должен быть действительным
        let claims = manager.verify_token(&new_pair.access_token).await.unwrap();

        assert_eq!(claims.sub, "stepan");
        assert_eq!(claims.permissions, "+@admin");
    }

    #[tokio::test]
    async fn test_token_introspection() {
        let manager = setup_manager().await;
        let pair = manager
            .generate_token_pair("pavel", &["+@read", "+set"])
            .await
            .unwrap();
        let claims = manager.introspect(&pair.access_token).await.unwrap();

        assert_eq!(claims.sub, "pavel");
        assert_eq!(claims.permissions, "+@read,+set");
        assert!(claims.exp > claims.iat);
    }
}
