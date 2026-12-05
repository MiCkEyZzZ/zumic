//! Password hashing and verification using Argon2id.
//!
//! Provides password hashing with randomly generated salts and optional
//! peppering. A shared Argon2id instance is configured with application-wide
//! parameters and reused for all hashing and verification operations.
//!
//! Password hashes are encoded using the PHC string format, which stores
//! the algorithm parameters and salt alongside the derived hash.

use std::sync::LazyLock;

use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Algorithm, Argon2, Params, Version,
};
use num_cpus;
use rand::rngs::OsRng;

use crate::PasswordError;

/// Argon2 memory cost in kibibytes (64 MiB).
const MEMORY_COST_KIB: u32 = 64 * 1024; // 64 MiB

/// Number of Argon2 iterations.
const TIME_COST: u32 = 3;

/// Shared Argon2id instance used throughout the application.
static ARGON2: LazyLock<Argon2> = LazyLock::new(|| {
    // Получаем число потоков динамически
    let parallelism = num_cpus::get() as u32;
    let params = Params::new(MEMORY_COST_KIB, TIME_COST, parallelism, None)
        .expect("Неверные параметры Argon2");

    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
});

/// Derives a password hash using Argon2id.
///
/// # Errors
///
/// - [`PasswordError::Hash`] if Argon2 fails to derive the password hash.
pub fn hash_password(
    password: &str,
    pepper: Option<&str>,
) -> Result<String, PasswordError> {
    let mut pwd = String::with_capacity(password.len() + pepper.map_or(0, str::len));

    pwd.push_str(password);

    if let Some(pep) = pepper {
        pwd.push_str(pep);
    }

    let salt = SaltString::generate(&mut OsRng);

    ARGON2
        .hash_password(pwd.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_| PasswordError::Hash)
}

/// Verifies a password against an existing Argon2id hash.
///
/// # Errors
///
/// - [`PasswordError::Verify`] if the supplied hash cannot be parsed.
pub fn verify_password(
    hash: &str,
    password: &str,
    pepper: Option<&str>,
) -> Result<bool, PasswordError> {
    let mut pwd = String::with_capacity(password.len() + pepper.map_or(0, str::len));

    pwd.push_str(password);

    if let Some(pep) = pepper {
        pwd.push_str(pep);
    }

    let parsed = PasswordHash::new(hash).map_err(|_| PasswordError::Verify)?;

    Ok(ARGON2.verify_password(pwd.as_bytes(), &parsed).is_ok())
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_PEPPER: &str = "super_pepper";

    #[test]
    fn test_hash_and_verify_no_pepper() {
        let password = "password123";
        let hash = hash_password(password, None).expect("Hash should succeed");

        assert!(verify_password(&hash, password, None).unwrap());
    }

    #[test]
    fn test_hash_and_verify_with_pepper() {
        let password = "password123";
        let hash = hash_password(password, Some(TEST_PEPPER)).expect("Hash should succeed");

        assert!(!verify_password(&hash, password, None).unwrap());
        assert!(verify_password(&hash, password, Some(TEST_PEPPER)).unwrap());
    }

    #[test]
    fn test_verify_password_failure() {
        let hash = hash_password("correct", None).unwrap();

        assert!(!verify_password(&hash, "wrong", None).unwrap());
    }

    #[test]
    fn test_verify_invalid_hash() {
        assert!(verify_password("invalid_hash", "any", None).is_err());
    }
}
