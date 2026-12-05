//! Session lifecycle management.
//!
//! Provides [`SessionManager`] for creating, validating, inspecting, and
//! revoking user sessions.
//!
//! The manager supports configurable session storage, optional token
//! integration, client fingerprint validation, per-user session limits,
//! and automatic cleanup of expired sessions.
//!
//! Session storage is shared through an asynchronous read-write lock.
//! A background cleanup task is started when the manager is constructed
//! and is aborted when the manager is dropped.

use std::sync::Arc;

use tokio::{sync::RwLock, task::JoinHandle};
use zumic_error::SessionError;

use crate::{
    auth::{
        session::{cleanup::spawn_cleanup_task, SessionConfig, SessionData, SessionId},
        TokenClaims, TokenManager,
    },
    engine::SessionStorage,
    InMemoryStore,
};

/// Manages the lifecycle of authenticated user sessions.
pub struct SessionManager<S = InMemoryStore>
where
    S: SessionStorage,
{
    /// Shared session storage protected by an asynchronous read-write lock.
    storage: Arc<RwLock<S>>,

    /// Session lifetime, validation, and cleanup configuration.
    config: SessionConfig,

    /// Optional token manager used to check and revoke associated tokens.
    token_manager: Option<Arc<TokenManager>>,

    /// Handle to the background task responsible for expired-session cleanup.
    cleanup_handle: Option<JoinHandle<()>>,
}

impl SessionManager<InMemoryStore> {
    /// Creates a session manager backed by an in-memory store.
    #[must_use]
    pub fn new(config: SessionConfig) -> Self {
        let storage = Arc::new(RwLock::new(InMemoryStore::new()));
        let cleanup_handle = Some(spawn_cleanup_task(storage.clone(), config.cleanup_interval));
        Self {
            storage,
            config,
            token_manager: None,
            cleanup_handle,
        }
    }

    /// Creates a session manager with token management integration.
    #[must_use]
    pub fn with_token_manager(
        config: SessionConfig,
        token_manager: Arc<TokenManager>,
    ) -> Self {
        let storage = Arc::new(RwLock::new(InMemoryStore::new()));
        let cleanup_handle = Some(spawn_cleanup_task(storage.clone(), config.cleanup_interval));
        Self {
            storage,
            config,
            token_manager: Some(token_manager),
            cleanup_handle,
        }
    }
}

impl<S> SessionManager<S>
where
    S: SessionStorage + 'static,
{
    /// Creates a session manager using a custom storage backend.
    pub fn with_storage(
        storage: S,
        config: SessionConfig,
    ) -> Self {
        let storage = Arc::new(RwLock::new(storage));
        let cleanup_handle = Some(spawn_cleanup_task(storage.clone(), config.cleanup_interval));
        Self {
            storage,
            config,
            token_manager: None,
            cleanup_handle,
        }
    }

    /// Creates a session for a user.
    ///
    /// # Errors
    ///
    /// - [`SessionError`] if the session cannot be inserted into the storage
    ///   backend.
    pub async fn create_session(
        &self,
        username: impl Into<String>,
        ip_address: Option<String>,
    ) -> Result<SessionId, SessionError> {
        self.create_session_full(username, None, ip_address, None)
            .await
    }

    /// Creates a session from authentication token claims.
    ///
    /// # Errors
    ///
    /// - [`SessionError`] if the new session cannot be inserted into the
    ///   storage backend.
    pub async fn create_session_from_token(
        &self,
        token_claims: TokenClaims,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<SessionId, SessionError> {
        let username = token_claims.sub.clone();
        let session_id = SessionId::new();

        let session_data = SessionData::new_with_token(
            username.clone(),
            token_claims,
            ip_address,
            user_agent,
            self.config.ttl,
        );

        let storage = self.storage.write().await;

        // проверяем лимит сессий на пользователя
        if let Some(max) = self.config.max_sessions_per_user {
            let mut user_sessions = storage.get_user_sessions(&username);

            if user_sessions.len() >= max {
                user_sessions.sort_by_key(|(_, data)| data.created_at);
                if let Some((oldest_id, _)) = user_sessions.first() {
                    storage.remove_session(oldest_id);
                }
            }
        }

        storage.insert_session(session_id.clone(), session_data)?;

        Ok(session_id)
    }

    /// Creates a session with optional token and client information.
    ///
    /// # Errors
    ///
    /// - [`SessionError`] if the session cannot be inserted into the storage
    ///   backend.
    pub async fn create_session_full(
        &self,
        username: impl Into<String>,
        token_id: Option<String>,
        ip_address: Option<String>,
        user_agent: Option<String>,
    ) -> Result<SessionId, SessionError> {
        let username = username.into();

        // проверяем лимит сессий
        if let Some(max) = self.config.max_sessions_per_user {
            let storage = self.storage.read().await;
            let mut user_sessions = storage.get_user_sessions(&username);

            if user_sessions.len() >= max {
                user_sessions.sort_by_key(|(_, data)| data.created_at);
                if let Some((oldest_id, _)) = user_sessions.first() {
                    drop(storage);
                    let storage = self.storage.write().await;
                    storage.remove_session(oldest_id);
                }
            }
        }

        let session_id = SessionId::new();
        let session_data =
            SessionData::new_full(username, token_id, ip_address, user_agent, self.config.ttl);
        let storage = self.storage.write().await;

        storage.insert_session(session_id.clone(), session_data)?;

        Ok(session_id)
    }

    /// Validates a session and refreshes its activity timestamp.
    ///
    /// # Errors
    ///
    /// - [`SessionError`] if the session does not exist, has expired, or fails
    ///   IP address validation.
    pub async fn validate_session(
        &self,
        session_id: &SessionId,
        ip_address: Option<&str>,
    ) -> Result<(), SessionError> {
        let storage = self.storage.write().await;

        storage.with_session(session_id, |session| {
            if session.is_expired() {
                return Err(SessionError::Expired);
            }

            if self.config.validate_ip && !session.validate_ip(ip_address) {
                return Err(SessionError::IpMismatch);
            }

            session.update_activity(self.config.ttl);
            Ok(())
        })?
    }

    /// Validates a session, its token, and its client fingerprint.
    ///
    /// # Errors
    ///
    /// - [`SessionError`] if the session is missing, expired, associated with
    ///   an expired or revoked token, or fails client fingerprint validation.
    pub async fn validate_session_full(
        &self,
        session_id: &SessionId,
        ip_address: Option<&str>,
        user_agent: Option<&str>,
    ) -> Result<(), SessionError> {
        let storage = self.storage.write().await;

        storage.with_session(session_id, |session| {
            // проверяем истечение сессии
            if session.is_expired() {
                return Err(SessionError::Expired);
            }

            // проверяем истечение JWT токена
            if session.is_token_expired() {
                return Err(SessionError::TokenExpired);
            }

            // проверяем отзыв токена
            if let (Some(token_manager), Some(jti)) = (&self.token_manager, session.token_id()) {
                if token_manager.is_revoked(jti) {
                    return Err(SessionError::TokenRevoked);
                }
            }

            // fingerprint
            if self.config.validate_ip && !session.validate_ip(ip_address) {
                return Err(SessionError::IpMismatch);
            }
            if self.config.validate_user_agent && !session.validate_user_agent(user_agent) {
                return Err(SessionError::UserAgentMismatch);
            }

            // обновляем активность
            session.update_activity(self.config.ttl);

            Ok(())
        })?
    }

    /// Retrieves the username associated with a session.
    ///
    /// # Errors
    ///
    /// - [`SessionError::NotFound`] if the session does not exist, or
    ///   [`SessionError::Expired`] if the session has expired.
    pub async fn get_username(
        &self,
        session_id: &SessionId,
    ) -> Result<String, SessionError> {
        let storage = self.storage.write().await;

        let session = storage
            .get_session(session_id)
            .ok_or(SessionError::NotFound)?;

        if session.is_expired() {
            storage.remove_session(session_id);
            return Err(SessionError::Expired);
        }

        Ok(session.username.clone())
    }

    /// Retrieves the complete data associated with a session.
    ///
    /// # Errors
    ///
    /// - [`SessionError::NotFound`] if the session does not exist, or
    ///   [`SessionError::Expired`] if the session has expired.
    pub async fn get_session_info(
        &self,
        session_id: &SessionId,
    ) -> Result<SessionData, SessionError> {
        let storage = self.storage.read().await;
        let session = storage
            .get_session(session_id)
            .ok_or(SessionError::NotFound)?;

        if session.is_expired() {
            drop(storage);
            let storage = self.storage.write().await;
            storage.remove_session(session_id);
            return Err(SessionError::Expired);
        }

        Ok(session)
    }

    /// Revokes and removes a session.
    ///
    /// # Errors
    ///
    /// - [`SessionError::NotFound`] if the session does not exist.
    pub async fn revoke_session(
        &self,
        session_id: &SessionId,
    ) -> Result<(), SessionError> {
        let storage = self.storage.write().await;

        // получаем сессию перед удалением, чтобы отозвать токен
        if let Some(session) = storage.get_session(session_id) {
            // если есть связанные токен и TokenManager, отзывает токен
            if let (Some(token_manager), Some(claims)) =
                (&self.token_manager, &session.token_claims)
            {
                token_manager.revoke_token(&claims.jti, claims.exp);
            }
        }

        storage
            .remove_session(session_id)
            .ok_or(SessionError::NotFound)?;
        Ok(())
    }

    /// Revokes and removes all sessions belonging to a user.
    ///
    /// # Errors
    ///
    /// - [`SessionError`] if the storage backend reports an error while
    ///   removing the user's sessions.
    pub async fn revoke_user_sessions(
        &self,
        username: &str,
    ) -> Result<usize, SessionError> {
        let storage = self.storage.write().await;

        // получаем все сессии пользователя для отзыва токенов
        let user_sessions = storage.get_user_sessions(username);

        // отзываем все токены, если есть TokenManager
        if let Some(token_manager) = &self.token_manager {
            for (_, session) in &user_sessions {
                if let Some(claims) = &session.token_claims {
                    token_manager.revoke_token(&claims.jti, claims.exp);
                }
            }
        }

        let count = storage.remove_user_sessions(username);
        Ok(count)
    }

    /// Returns the number of sessions currently associated with a user.
    pub async fn count_user_sessions(
        &self,
        username: &str,
    ) -> usize {
        let storage = self.storage.read().await;
        storage.get_user_sessions(username).len()
    }

    /// Returns all sessions associated with a user.
    pub async fn list_user_sessions(
        &self,
        username: &str,
    ) -> Vec<(SessionId, SessionData)> {
        let storage = self.storage.read().await;
        storage.get_user_sessions(username)
    }

    /// Removes expired sessions from the storage backend.
    pub async fn cleanup_expired(&self) -> usize {
        let storage = self.storage.read().await;
        storage.cleanup_expired()
    }

    /// Returns the total number of sessions in the storage backend.
    pub async fn total_sessions(&self) -> usize {
        let storage = self.storage.read().await;
        storage.len_session()
    }
}

impl<S> Drop for SessionManager<S>
where
    S: SessionStorage,
{
    fn drop(&mut self) {
        if let Some(handle) = self.cleanup_handle.take() {
            handle.abort();
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn test_create_and_validate_session() {
        let config = SessionConfig::default();
        let manager = SessionManager::new(config);
        let session_id = manager
            .create_session("anton", Some("127.0.0.1".to_string()))
            .await
            .unwrap();

        assert!(manager
            .validate_session(&session_id, Some("127.0.0.1"))
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn test_validate_nonexistent_session() {
        let config = SessionConfig::default();
        let manager = SessionManager::new(config);
        let fake_id = SessionId::new();
        let result = manager.validate_session(&fake_id, None).await;

        assert!(matches!(result, Err(SessionError::NotFound)));
    }

    #[tokio::test]
    async fn test_ip_validation() {
        let config = SessionConfig::builder().validate_ip(true).build();
        let manager = SessionManager::new(config);
        let session_id = manager
            .create_session("anton", Some("127.0.0.1".to_string()))
            .await
            .unwrap();

        // Правильный IP
        assert!(manager
            .validate_session(&session_id, Some("127.0.0.1"))
            .await
            .is_ok());

        // Неправильный IP
        let result = manager
            .validate_session(&session_id, Some("192.168.1.1"))
            .await;

        assert!(matches!(result, Err(SessionError::IpMismatch)));
    }

    #[tokio::test]
    async fn test_session_expiration() {
        tokio::time::pause();

        let config = SessionConfig::builder()
            .ttl(Duration::from_secs(10))
            .build();
        let manager = SessionManager::new(config);
        let session_id = manager
            .create_session("anton", None::<String>)
            .await
            .unwrap();

        // Сразу валидна
        assert!(manager.validate_session(&session_id, None).await.is_ok());

        // Через 11 секунд истекла
        tokio::time::advance(Duration::from_secs(11)).await;

        let result = manager.validate_session(&session_id, None).await;

        assert!(matches!(result, Err(SessionError::Expired)));
    }

    #[tokio::test]
    async fn test_max_sessions_per_user() {
        let config = SessionConfig::builder().max_sessions_per_user(2).build();
        let manager = SessionManager::new(config);
        let s1 = manager.create_session("anton", None).await.unwrap();
        let s2 = manager.create_session("anton", None).await.unwrap();

        // Обе валидны
        assert!(manager.validate_session(&s1, None).await.is_ok());
        assert!(manager.validate_session(&s2, None).await.is_ok());

        // Третья удалит самую старую (s1)
        let s3 = manager.create_session("anton", None).await.unwrap();

        // s1 удалена
        assert!(matches!(
            manager.validate_session(&s1, None).await,
            Err(SessionError::NotFound)
        ));

        // s2 и s3 валидны
        assert!(manager.validate_session(&s2, None).await.is_ok());
        assert!(manager.validate_session(&s3, None).await.is_ok());
    }

    #[tokio::test]
    async fn test_get_username() {
        let config = SessionConfig::default();
        let manager = SessionManager::new(config);
        let session_id = manager.create_session("anton", None).await.unwrap();
        let username = manager.get_username(&session_id).await.unwrap();

        assert_eq!(username, "anton");
    }

    #[tokio::test]
    async fn test_revoke_session() {
        let config = SessionConfig::default();
        let manager = SessionManager::new(config);
        let session_id = manager.create_session("anton", None).await.unwrap();

        assert!(manager.revoke_session(&session_id).await.is_ok());

        // Больше не существует
        let result = manager.validate_session(&session_id, None).await;

        assert!(matches!(result, Err(SessionError::NotFound)));
    }

    #[tokio::test]
    async fn test_revoke_user_sessions() {
        let config = SessionConfig::default();
        let manager = SessionManager::new(config);
        let s1 = manager.create_session("anton", None).await.unwrap();
        let s2 = manager.create_session("anton", None).await.unwrap();
        let s3 = manager.create_session("boris", None).await.unwrap();
        let count = manager.revoke_user_sessions("anton").await.unwrap();

        assert_eq!(count, 2);
        // anton сессии удалены
        assert!(matches!(
            manager.validate_session(&s1, None).await,
            Err(SessionError::NotFound)
        ));
        assert!(matches!(
            manager.validate_session(&s2, None).await,
            Err(SessionError::NotFound)
        ));
        // boris сессия осталась
        assert!(manager.validate_session(&s3, None).await.is_ok());
    }

    #[tokio::test]
    async fn test_count_user_sessions() {
        let config = SessionConfig::default();
        let manager = SessionManager::new(config);

        assert_eq!(manager.count_user_sessions("anton").await, 0);

        manager.create_session("anton", None).await.unwrap();
        manager.create_session("anton", None).await.unwrap();

        assert_eq!(manager.count_user_sessions("anton").await, 2);
    }

    #[tokio::test]
    async fn test_activity_update_extends_session() {
        tokio::time::pause();

        let config = SessionConfig::builder()
            .ttl(Duration::from_secs(10))
            .build();
        let manager = SessionManager::new(config);
        let session_id = manager.create_session("anton", None).await.unwrap();

        // Через 5 секунд валидируем (обновляем активность)
        tokio::time::advance(Duration::from_secs(5)).await;

        assert!(manager.validate_session(&session_id, None).await.is_ok());

        // Ещё через 7 секунд (12 с момента создания, но 7 с момента обновления)
        tokio::time::advance(Duration::from_secs(7)).await;

        // Всё ещё валидна благодаря обновлению
        assert!(manager.validate_session(&session_id, None).await.is_ok());
    }

    #[tokio::test]
    async fn test_no_ip_validation_when_disabled() {
        let config = SessionConfig::builder().validate_ip(false).build();
        let manager = SessionManager::new(config);
        let session_id = manager
            .create_session("anton", Some("127.0.0.1".to_string()))
            .await
            .unwrap();

        // Любой IP проходит
        assert!(manager
            .validate_session(&session_id, Some("192.168.1.1"))
            .await
            .is_ok());
        assert!(manager.validate_session(&session_id, None).await.is_ok());
    }
}
