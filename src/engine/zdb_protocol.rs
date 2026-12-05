//! ZDB file save/load helpers.
//!
//! Provides [`save_to_zdb`] and [`load_from_zdb`] for moving an
//! [`InMemoryStore`] to and from the ZDB stream format.

use std::{fs::File, io::BufWriter};

use zumic_error::{ResultExt, StatusCode, ZumicResult};

use super::{write_stream, CallbackHandler, InMemoryStore, Storage, StreamingParser};

/// Minimal error wrapper used during the error migration.
// NOTE: Temporary local wrapper until the error migration is complete.
#[derive(Debug)]
struct SimpleError(String);

/// Saves all keys and values from the store to a ZDB file.
///
/// Entries are written as key/value pairs: key first, then value.
///
/// # Errors
///
/// - Returns an error if the file cannot be created or written.
pub fn save_to_zdb(
    store: &InMemoryStore,
    path: &str,
) -> ZumicResult<()> {
    let file = File::create(path).context("Failed to create ZDB file")?;
    let mut writer = BufWriter::new(file);
    let items = store.iter().map(|(k, v)| (k.clone(), v.clone()));

    write_stream(&mut writer, items)
}

/// Loads keys and values from a ZDB file into the given store.
///
/// Each entry is expected to be a string key followed by an arbitrary value.
///
/// # Errors
///
/// - Returns an error if the file cannot be opened or parsed, or if a key
///   cannot be stored.
pub fn load_from_zdb(
    store: &mut InMemoryStore,
    path: &str,
) -> ZumicResult<()> {
    let file = File::open(path).context("Failed to open ZDB file")?;
    let mut parser = StreamingParser::new(file);

    let mut handler = CallbackHandler::new(|key, value| {
        store.set(&key, value).map_err(|e| {
            // Temporary conversion from the legacy error to `StackError`.
            zumic_error::StackError::new(SimpleError(format!("store.set failed: {e}")))
        })
    });

    parser.parse(&mut handler)
}

impl std::fmt::Display for SimpleError {
    fn fmt(
        &self,
        f: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for SimpleError {}

impl zumic_error::ErrorExt for SimpleError {
    fn status_code(&self) -> StatusCode {
        StatusCode::Internal
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn client_message(&self) -> String {
        "Internal server error".to_string()
    }

    fn log_message(&self) -> String {
        self.0.clone()
    }

    fn metrics_tags(&self) -> Vec<(&'static str, String)> {
        vec![
            ("error_type", "simple".to_string()),
            ("status_code", self.status_code().to_string()),
        ]
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::*;
    use crate::{Sds, Value};

    #[test]
    fn test_zdb_save_and_load_roundtrip() {
        // Unique test file name based on a timestamp.
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let test_path = format!("test_zdb_roundtrip_{ts}.zdb");
        // 1. Create and populate a test store.
        let store = InMemoryStore::default();

        store.set(&Sds::from_str("key1"), Value::Int(123)).unwrap();
        store
            .set(&Sds::from_str("key2"), Value::Bool(true))
            .unwrap();
        store
            .set(&Sds::from_str("key3"), Value::Str(Sds::from_str("hello")))
            .unwrap();

        // 2. Save it to a file.
        save_to_zdb(&store, &test_path).unwrap();

        // 3. Load it into another store.
        let mut loaded = InMemoryStore::default();

        load_from_zdb(&mut loaded, &test_path).unwrap();

        // 4. Verify that the key counts match.
        let store_count = store.iter().count();
        let loaded_count = loaded.iter().count();

        assert_eq!(
            store_count, loaded_count,
            "Key count mismatch: {store_count} vs {loaded_count}"
        );

        // 5. Verify that all key/value pairs match.
        for (k, v) in store.iter() {
            let loaded_val = loaded.get(&k).unwrap();

            assert!(loaded_val.is_some(), "Key {k:?} not found after loading");
            assert_eq!(
                loaded_val,
                Some(v.clone()),
                "Value mismatch for key {k:?}: expected {v:?}, got {loaded_val:?}"
            );
        }

        // Cleanup.
        let _ = fs::remove_file(&test_path);
    }

    #[test]
    fn test_empty_store_roundtrip() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let test_path = format!("test_zdb_empty_{ts}.zdb");
        let store = InMemoryStore::default();

        save_to_zdb(&store, &test_path).unwrap();

        let mut loaded = InMemoryStore::default();

        load_from_zdb(&mut loaded, &test_path).unwrap();

        assert_eq!(store.iter().count(), 0);
        assert_eq!(loaded.iter().count(), 0);

        let _ = std::fs::remove_file(&test_path);
    }

    #[test]
    fn test_large_value_roundtrip() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let test_path = format!("test_zdb_large_{ts}.zdb");
        let store = InMemoryStore::default();
        let big = "x".repeat(200_000); // 200 KB, can be increased.

        store
            .set(
                &crate::Sds::from_str("big"),
                crate::Value::Str(crate::Sds::from_str(&big)),
            )
            .unwrap();

        save_to_zdb(&store, &test_path).unwrap();

        let mut loaded = InMemoryStore::default();

        load_from_zdb(&mut loaded, &test_path).unwrap();

        assert_eq!(store.iter().count(), loaded.iter().count());
        assert_eq!(
            loaded.get(&crate::Sds::from_str("big")).unwrap(),
            Some(crate::Value::Str(crate::Sds::from_str(&big)))
        );

        let _ = std::fs::remove_file(&test_path);
    }

    #[test]
    fn test_many_items_roundtrip() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let test_path = format!("test_zdb_many_{ts}.zdb");
        let store = InMemoryStore::default();
        let n = 1_000; // raise to 10_000 for an integration test.

        for i in 0..n {
            let key = format!("k{i}");

            store
                .set(&crate::Sds::from_str(&key), crate::Value::Int(i64::from(i)))
                .unwrap();
        }

        save_to_zdb(&store, &test_path).unwrap();

        let mut loaded = InMemoryStore::default();

        load_from_zdb(&mut loaded, &test_path).unwrap();

        assert_eq!(store.iter().count(), loaded.iter().count());

        for i in 0..n {
            let key = crate::Sds::from_str(&format!("k{i}"));
            let v = loaded.get(&key).unwrap();

            assert_eq!(v, Some(crate::Value::Int(i64::from(i))));
        }

        let _ = std::fs::remove_file(&test_path);
    }

    #[test]
    fn test_truncated_file_fails() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let test_path = format!("test_zdb_trunc_{ts}.zdb");
        // Prepare a normal file.
        let store = InMemoryStore::default();

        store
            .set(&crate::Sds::from_str("k"), crate::Value::Int(1))
            .unwrap();

        save_to_zdb(&store, &test_path).unwrap();

        // Truncate the last byte.
        let meta = std::fs::metadata(&test_path).unwrap();
        let len = meta.len();

        assert!(len > 0);

        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(&test_path)
            .unwrap();
        // Cut the last byte; for tiny files this removes one byte.
        let new_len = len.saturating_sub(1);

        f.set_len(new_len).unwrap();

        drop(f);

        // Loading must fail with `UnexpectedEof` or `InvalidData`.
        let mut loaded = InMemoryStore::default();
        let res = load_from_zdb(&mut loaded, &test_path);

        assert!(
            res.is_err(),
            "Expected error when loading truncated file, got Ok"
        );

        let _ = std::fs::remove_file(&test_path);
    }
}
