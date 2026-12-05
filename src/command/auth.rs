//! Authentication and access control commands.
//!
//! This module defines commands for authenticating users and managing
//! user access control rules.
//!
//! Currently supported functionality:
//!
//! - [`AuthCommand`] authenticates a user by comparing the supplied password
//!   with the password stored under the `user:<username>` key.
//! - [`AclSetUserCommand`] represents the `ACL SETUSER` command.
//! - [`AclGetUserCommand`] represents the `ACL GETUSER` command.
//! - [`AclDelUserCommand`] represents the `ACL DELUSER` command.
//!
//! The ACL management commands are declared but are not implemented yet.
//! Authentication currently returns a status value and does not establish
//! or update a session.
//!
//! All commands implement [`CommandExecute`] and operate on the storage
//! engine through its command execution interface.

use crate::{CommandExecute, Sds, StorageEngine, StoreError, Value};

/// Authenticates a user against the password stored in the storage engine.
#[derive(Debug)]
pub struct AuthCommand {
    /// Username to authenticate
    pub user: String,

    /// Password supplied for authentication
    pub pass: String,
}

impl CommandExecute for AuthCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let user_key = Sds::from_str(&format!("user:{}", self.user));
        match store.get(&user_key)? {
            Some(Value::Str(ref stored_password)) => {
                let stored_password = stored_password
                    .as_str()
                    .map_err(|_| StoreError::InvalidType)?;
                if stored_password == self.pass {
                    // Тут по-хорошему нужно бы выставлять состояние сессии
                    Ok(Value::Str(Sds::from_str("AUTH_OK")))
                } else {
                    Ok(Value::Str(Sds::from_str("AUTH_FAILED")))
                }
            }
            Some(_) => Err(StoreError::InvalidType),
            None => Ok(Value::Str(Sds::from_str("USER_NOT_FOUND"))),
        }
    }

    fn command_name(&self) -> &'static str {
        "AUTH"
    }
}

/// Represents a command for creating or updating a user's access control rules.
#[derive(Debug)]
pub struct AclSetUserCommand {
    /// Username whose access control rules should be configured
    pub user: String,

    /// Access control rules to assign to the user
    pub rules: Vec<String>,
}

impl CommandExecute for AclSetUserCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ACL SETUSER is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ACL SETUSER"
    }
}

/// Represents a command for retrieving a user's access control configuration.
#[derive(Debug)]
pub struct AclGetUserCommand {
    /// Username whose access control configuration should be retrieved
    pub user: String,
}

impl CommandExecute for AclGetUserCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ACL GETUSER is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ACL GETUSER"
    }
}

/// Represents a command for deleting a user from the access control list.
#[derive(Debug)]
pub struct AclDelUserCommand {
    /// Username to remove from the access control list
    pub user: String,
}

impl CommandExecute for AclDelUserCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ACL DELUSER is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ACL DELUSER"
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InMemoryStore;

    fn create_store() -> StorageEngine {
        StorageEngine::Memory(InMemoryStore::new())
    }

    #[test]
    fn test_auth_success() {
        let mut store = create_store();
        store
            .set(
                &Sds::from_str("user:admin"),
                Value::Str(Sds::from_str("secret")),
            )
            .unwrap();

        let cmd = AuthCommand {
            user: "admin".into(),
            pass: "secret".into(),
        };
        let result = cmd.execute(&mut store).unwrap();
        assert_eq!(result, Value::Str(Sds::from_str("AUTH_OK")));
    }

    #[test]
    fn test_auth_wrong_password() {
        let mut store = create_store();
        store
            .set(
                &Sds::from_str("user:admin"),
                Value::Str(Sds::from_str("secret")),
            )
            .unwrap();

        let cmd = AuthCommand {
            user: "admin".into(),
            pass: "wrongpass".into(),
        };
        let result = cmd.execute(&mut store).unwrap();
        assert_eq!(result, Value::Str(Sds::from_str("AUTH_FAILED")));
    }

    #[test]
    fn test_auth_user_not_found() {
        let mut store = create_store();

        let cmd = AuthCommand {
            user: "ghost".into(),
            pass: "nopass".into(),
        };
        let result = cmd.execute(&mut store).unwrap();
        assert_eq!(result, Value::Str(Sds::from_str("USER_NOT_FOUND")));
    }

    #[test]
    fn test_auth_invalid_type() {
        let mut store = create_store();
        store
            .set(&Sds::from_str("user:admin"), Value::Int(42))
            .unwrap(); // должно быть строка

        let cmd = AuthCommand {
            user: "admin".into(),
            pass: "secret".into(),
        };
        let result = cmd.execute(&mut store);
        assert!(matches!(result, Err(StoreError::InvalidType)));
    }
}
